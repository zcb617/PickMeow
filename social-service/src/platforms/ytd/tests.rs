use super::*;

#[test]
fn only_final_audio_in_the_ytd_task_directory_marks_remote_completion() -> io::Result<()> {
    for prefix in ["youtube-transcript-v1-", "bilibili-transcript-v1-"] {
        let root = tempfile::tempdir()?;
        let task = root.path().join(format!("{prefix}test"));
        fs::create_dir(&task)?;
        fs::write(root.path().join("audio.m4a"), b"outside")?;
        fs::write(task.join("audio.m4a.part"), b"partial")?;
        assert!(!finalized_audio(root.path()));
        fs::rename(task.join("audio.m4a.part"), task.join("audio.m4a"))?;
        assert!(finalized_audio(root.path()));
        fs::remove_file(task.join("audio.m4a"))?;
        fs::write(task.join("audio.wav"), b"")?;
        assert!(!finalized_audio(root.path()));
        fs::write(task.join("audio.tmp"), b"temporary")?;
        assert!(!finalized_audio(root.path()));
    }
    Ok(())
}

#[test]
fn invocation_directories_are_private_unique_and_cleaned_on_drop() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let first = InvocationDir::create(root.path()).unwrap();
    let second = InvocationDir::create(root.path()).unwrap();
    assert_ne!(first.path(), second.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(first.path())?.permissions().mode() & 0o777,
            0o700
        );
    }
    drop(first);
    drop(second);
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[cfg(unix)]
pub(super) fn fake_cli(root: &Path, body: &str) -> Cli {
    use std::os::unix::fs::PermissionsExt;
    let executable = root.join("ytd");
    fs::write(&executable, format!("#!/usr/bin/env python3\n{body}")).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let temp_root = root.join("scratch");
    fs::create_dir(&temp_root).unwrap();
    Cli {
        executable,
        temp_root,
        invocations: Arc::default(),
        policy: YtdPolicy::default(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn transcript_permit_is_shared_but_info_list_and_channel_do_not_wait() {
    // Acquiring the same process-wide permit prevents either platform from launching Whisper.
    let _permit = TRANSCRIPTS.acquire().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let cli = fake_cli(
        root.path(),
        "import json\nprint(json.dumps({'ok':True,'data':{'done':True}}))\n",
    );
    let blocked = tokio::time::timeout(
        Duration::from_millis(30),
        cli.invoke::<serde_json::Value>(Operation::Transcript(
            "https://www.youtube.com/watch?v=synthetic",
            false,
        )),
    )
    .await;
    assert!(blocked.is_err());
    let blocked = tokio::time::timeout(
        Duration::from_millis(30),
        cli.invoke::<serde_json::Value>(Operation::Transcript(
            "https://www.bilibili.com/video/BV1aaaaaaaaa",
            false,
        )),
    )
    .await;
    assert!(blocked.is_err());
    for operation in [
        Operation::Info("synthetic"),
        Operation::List {
            url: "synthetic",
            limit: 10,
        },
        Operation::Channel("synthetic"),
    ] {
        assert_eq!(
            cli.invoke::<serde_json::Value>(operation).await.unwrap()["done"],
            true
        );
    }
    assert!(cli.temp_root.read_dir().unwrap().next().is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn shared_cli_keeps_cookie_arguments_and_po_token_environment_isolated() {
    let root = tempfile::tempdir().unwrap();
    let mut cli=fake_cli(root.path(),"import json,os,sys\nprint(json.dumps({'ok':True,'data':{'args':sys.argv[1:],'po':os.environ.get('PO_TOKEN_ENABLED'),'provider':os.environ.get('PO_TOKEN_PROVIDER_URL')}}))\n");
    cli.policy.cookies = Some(root.path().join("private cookies.txt"));
    let reply: serde_json::Value = cli
        .invoke(Operation::Info(
            "https://www.bilibili.com/video/BV1aaaaaaaaa",
        ))
        .await
        .unwrap();
    assert_eq!(
        reply["args"],
        serde_json::json!([
            "info",
            "https://www.bilibili.com/video/BV1aaaaaaaaa",
            "--cookies",
            cli.policy.cookies,
            "--json"
        ])
    );
    assert_eq!(reply["po"], "false");
    assert!(reply["provider"].is_null());
    cli.policy.provider_url = Some("http://127.0.0.1:12345".into());
    let reply: serde_json::Value = cli.invoke(Operation::Info("synthetic")).await.unwrap();
    assert_eq!(reply["po"], "true");
    assert_eq!(reply["provider"], "http://127.0.0.1:12345");
}

#[cfg(unix)]
#[tokio::test]
async fn shared_envelope_rejects_inconsistent_exit_status_and_invalid_output() {
    for output in [
        "{'ok':False,'data':1}",
        "{'ok':True,'data':1,'error':{'code':'bad'}}",
        "{'ok':False,'error':{'code':'EXECUTION_FAILED'}}",
    ] {
        let root = tempfile::tempdir().unwrap();
        let cli = fake_cli(
            root.path(),
            &format!("import json\nprint(json.dumps({output}))\n"),
        );
        assert!(matches!(
            cli.invoke::<serde_json::Value>(Operation::Info("synthetic"))
                .await,
            Err(Error::InvalidResponse)
        ));
    }
    let root = tempfile::tempdir().unwrap();
    let cli=fake_cli(root.path(),"import json,sys\nprint(json.dumps({'ok':False,'error':{'code':'EXECUTION_FAILED','message':'HTTP 412'}}))\nsys.exit(1)\n");
    assert!(
        matches!(cli.invoke::<serde_json::Value>(Operation::Info("synthetic")).await,Err(Error::Remote(CliError {code,..},false)) if code=="EXECUTION_FAILED")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_cancels_waiting_transcript_and_both_platform_processes() {
    let _permit = TRANSCRIPTS.acquire().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let cli = Arc::new(fake_cli(root.path(), "import time\ntime.sleep(30)\n"));
    let first = {
        let cli = cli.clone();
        tokio::spawn(async move {
            cli.invoke::<serde_json::Value>(Operation::Info(
                "https://www.youtube.com/watch?v=synthetic",
            ))
            .await
        })
    };
    let second = {
        let cli = cli.clone();
        tokio::spawn(async move {
            cli.invoke::<serde_json::Value>(Operation::Info(
                "https://www.bilibili.com/video/BV1aaaaaaaaa",
            ))
            .await
        })
    };
    let third = {
        let cli = cli.clone();
        tokio::spawn(async move {
            cli.invoke::<serde_json::Value>(Operation::Transcript(
                "https://www.bilibili.com/video/BV1aaaaaaaaa",
                false,
            ))
            .await
        })
    };
    // Registration occurs before both process launch and waiting for the shared permit.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if cli.invocations.active.lock().unwrap().active == 3 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let invocations = cli.invocations.clone();
    assert!(
        tokio::task::spawn_blocking(move || invocations.shutdown(Duration::from_secs(5)))
            .await
            .unwrap()
    );
    for task in [first, second, third] {
        assert!(matches!(task.await.unwrap(), Err(Error::Cancelled)));
    }
    assert!(cli.temp_root.read_dir().unwrap().next().is_none());
}
