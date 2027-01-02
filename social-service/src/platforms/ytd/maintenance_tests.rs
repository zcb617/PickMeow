use super::*;

#[cfg(unix)]
#[tokio::test]
async fn maintenance_uses_exact_arguments_and_inherits_environment_without_collection_policy() {
    let _permit = TRANSCRIPTS.acquire().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut cli = super::tests::fake_cli(root.path(), "import json,os,sys\nprint(json.dumps({'ok':True,'data':{'version':'0.3.7','revision':1,'api_version':1,'distribution':'source','message':'源码版提示','args':sys.argv[1:],'env':dict(os.environ)}}))\n");
    cli.policy.cookies = Some(root.path().join("must-not-be-passed.txt"));
    cli.policy.provider_url = Some("must-not-be-passed".into());
    for args in [
        &["version"][..],
        &["update", "--check"],
        &["update", "--yes"],
    ] {
        let result: serde_json::Value = cli.maintenance(args).await.unwrap();
        let expected: Vec<_> = args.iter().copied().chain(["--json"]).collect();
        assert_eq!(result["args"], serde_json::json!(expected));
        for name in [
            "PO_TOKEN_ENABLED",
            "PO_TOKEN_PROVIDER_URL",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "DBUS_SESSION_BUS_ADDRESS",
            "XAUTHORITY",
            "TMPDIR",
        ] {
            assert_eq!(
                result["env"][name],
                serde_json::json!(std::env::var(name).ok())
            );
        }
    }
    assert_eq!(cli.version().await.unwrap().api_version, 1);
    let check = cli.check_update().await.unwrap();
    assert_eq!(check.distribution.as_deref(), Some("source"));
    assert!(check.current.is_none());
    assert!(check.current_revision.is_none());
    assert!(check.latest.is_none());
    assert!(check.latest_revision.is_none());
    assert!(check.available.is_none());
    assert!(check.updated.is_none());
    assert_eq!(
        cli.run_update().await.unwrap().message.as_deref(),
        Some("源码版提示")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn update_and_collection_exclude_each_other_but_queries_remain_available() {
    let root = tempfile::tempdir().unwrap();
    let cli = super::tests::fake_cli(root.path(), "import json\nprint(json.dumps({'ok':True,'data':{'version':'0.3.7','revision':1,'api_version':1,'distribution':'deb'}}))\n");
    let business = cli.invocations.begin().unwrap();
    assert!(matches!(
        cli.run_update().await,
        Err(Error::Busy(
            "当前有视频采集或转写任务正在运行，请等待完成后再更新 ytd"
        ))
    ));
    assert!(cli.version().await.is_ok());
    assert!(cli.check_update().await.is_ok());
    drop(business);
    let update = cli.invocations.begin_update().unwrap();
    assert!(matches!(
        cli.run_update().await,
        Err(Error::Busy("已有 ytd 更新正在进行"))
    ));
    assert!(matches!(
        cli.invoke::<serde_json::Value>(Operation::Info("synthetic"))
            .await,
        Err(Error::Updating)
    ));
    assert!(cli.version().await.is_ok());
    assert!(cli.check_update().await.is_ok());
    drop(update);
    assert!(cli.invocations.begin().is_ok());
    assert!(cli.run_update().await.is_ok());
    assert!(cli.invocations.shutdown(Duration::ZERO));
    assert!(matches!(cli.version().await, Err(Error::Cancelled)));
    assert!(matches!(cli.check_update().await, Err(Error::Cancelled)));
    assert!(matches!(cli.run_update().await, Err(Error::Cancelled)));
}

#[cfg(unix)]
#[tokio::test]
async fn failed_or_cancelled_updates_release_the_guard_and_clean_children() {
    let root = tempfile::tempdir().unwrap();
    let cli = super::tests::fake_cli(root.path(), "print('invalid json')\n");
    assert!(matches!(
        cli.run_update().await,
        Err(Error::InvalidResponse)
    ));
    assert!(cli.invocations.begin().is_ok());
    fs::write(
        &cli.executable,
        "#!/usr/bin/env python3\nimport time\ntime.sleep(30)\n",
    )
    .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(200), cli.run_update())
            .await
            .is_err()
    );
    assert!(cli.invocations.begin().is_ok());
    assert!(cli.temp_root.read_dir().unwrap().next().is_none());
}
