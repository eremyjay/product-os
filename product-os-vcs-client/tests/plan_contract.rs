use product_os_vcs_client::{execute, plan, ExecutionError, GitRequest, PlanAction};
use std::{ffi::OsString, fs};

#[test]
fn a_changed_route_cannot_execute_an_old_plan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let config = root.join(".patchwork-client.toml");
    fs::write(&config, "schema_version = 1\nmode = 'git'\n").unwrap();
    let request = GitRequest {
        arguments: vec!["-C".into(), root.as_os_str().to_owned(), "status".into()],
    };
    let view = request.command_view().unwrap();
    assert_eq!(view.command, "status");
    assert_eq!(view.globals.len(), 2);
    let planned = plan(request).unwrap();
    assert!(matches!(planned.action(), PlanAction::GitPassthrough));
    fs::write(config, "schema_version = 1\nmode = 'dual'\n").unwrap();
    assert!(matches!(
        execute(&planned),
        Err(ExecutionError::StalePlan(_))
    ));
}

#[test]
fn unknown_global_options_remain_lossless() {
    let arguments = vec![OsString::from("--future-option"), OsString::from("status")];
    let request = GitRequest {
        arguments: arguments.clone(),
    };
    assert!(request.command_view().is_none());
    assert_eq!(request.arguments, arguments);
}
