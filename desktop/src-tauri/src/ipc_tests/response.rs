use super::{invoke, test, Value, WebviewWindowBuilder};
use crate::commands::contracts::{ApiResponse, CommandResult};
use serde_json::json;
use specta::{
    datatype::{DataType, NamedReference, NamedReferenceType, Reference},
    Type,
};
use std::{io, path::Path};
use tauri_specta::{BuilderConfiguration, LanguageExt};

pub(super) const RAW_COMMANDS: [&str; 10] = [
    "batch_screenshot",
    "get_article_video_poster",
    "get_bilibili_cover",
    "get_cover",
    "get_media",
    "get_short_post_media",
    "get_version_cover",
    "get_version_media",
    "get_youtube_cover",
    "short_post_screenshot",
];

pub(super) struct CheckedTypescript;

fn named(ty: &DataType) -> Option<(&NamedReference, &[(specta::datatype::Generic, DataType)])> {
    match ty {
        DataType::Reference(Reference::Named(reference)) => match &reference.inner {
            NamedReferenceType::Reference { generics, .. } => Some((reference, generics)),
            _ => None,
        },
        _ => None,
    }
}

impl LanguageExt for CheckedTypescript {
    type Error = specta_typescript::Error;

    fn export(self, cfg: &BuilderConfiguration, path: &Path) -> Result<(), Self::Error> {
        let mut types = cfg.types.clone();
        let expected = CommandResult::<bool>::definition(&mut types);
        let (result, [(_, success), (_, error)]) = named(&expected).unwrap() else {
            unreachable!("Specta must preserve std::result::Result and its two type arguments")
        };
        let envelope = named(success).unwrap().0.with_generics(vec![]);
        let result = result.with_generics(vec![]);
        let raw = <Result<tauri::ipc::Response, String>>::definition(&mut types);
        for command in &cfg.commands {
            let binary = RAW_COMMANDS.contains(&command.name.as_ref());
            let valid = if binary {
                command.result.as_ref() == Some(&raw)
            } else {
                command
                    .result
                    .as_ref()
                    .and_then(named)
                    .is_some_and(|(outer, args)| {
                        let [(_, ok), (_, err)] = args else {
                            return false;
                        };
                        outer.with_generics(vec![]) == result
                            && err == error
                            && named(ok).is_some_and(|(ty, args)| {
                                ty.with_generics(vec![]) == envelope && args.len() == 1
                            })
                    })
            };
            if !valid {
                let expected = if binary {
                    "Result<tauri::ipc::Response, String>"
                } else {
                    "Result<ApiResponse<T>, ApiResponse<()>>"
                };
                return Err(io::Error::other(format!(
                    "Command {} 必须返回 {expected}",
                    command.name
                ))
                .into());
            }
        }
        specta_typescript::Typescript::default().export(cfg, path)
    }
}

#[tauri::command]
fn false_response_fixture(fail: bool) -> CommandResult<bool> {
    if fail {
        return Err("查询失败".into());
    }
    Ok(ApiResponse::success(false))
}

#[test]
fn ipc_response_keeps_false_success_and_business_rejection_on_distinct_channels() {
    let app = test::mock_builder()
        .invoke_handler(tauri::generate_handler![false_response_fixture])
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        invoke(&view, "false_response_fixture", json!({"fail":false}))
            .unwrap()
            .deserialize::<Value>()
            .unwrap(),
        json!({"code":200,"message":"操作成功","data":false,"extendData":null})
    );
    assert_eq!(
        invoke(&view, "false_response_fixture", json!({"fail":true})).unwrap_err(),
        json!({"code":500,"message":"查询失败","data":null,"extendData":null})
    );
    assert!(invoke(&view, "false_response_fixture", json!({}))
        .unwrap_err()
        .as_str()
        .unwrap()
        .contains("fail"));
}

#[tauri::command]
fn bare_response_fixture() -> bool {
    false
}

#[tauri::command]
fn string_rejection_fixture() -> Result<ApiResponse<bool>, String> {
    Err("失败".into())
}

#[tauri::command]
fn data_rejection_fixture() -> Result<ApiResponse<bool>, ApiResponse<bool>> {
    Ok(ApiResponse::success(false))
}

#[test]
fn ipc_export_rejects_bare_returns_and_noncanonical_rejections() {
    let tmp = tempfile::tempdir().unwrap();
    let rejected = |commands, name| {
        let error = tauri_specta::Builder::<test::MockRuntime>::new()
            .commands(commands)
            .export(CheckedTypescript, tmp.path().join("commands.ts"))
            .unwrap_err();
        assert!(
            error.to_string().contains(&format!(
                "Command {name} 必须返回 Result<ApiResponse<T>, ApiResponse<()>>"
            )),
            "{error}"
        );
    };
    rejected(
        tauri_specta::collect_commands![bare_response_fixture],
        "bare_response_fixture",
    );
    rejected(
        tauri_specta::collect_commands![string_rejection_fixture],
        "string_rejection_fixture",
    );
    rejected(
        tauri_specta::collect_commands![data_rejection_fixture],
        "data_rejection_fixture",
    );
}
