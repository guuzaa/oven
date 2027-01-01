use super::{Arc, Command, TestAppContext, TurnId, Ui, fixture};
use oven_app::{InputId, NodeStatus};
use tokio::sync::mpsc;

#[gpui::test]
fn permission_summary_shows_the_policy_and_keeps_keyboard_navigation(cx: &mut TestAppContext) {
    use super::{Key, Locale};
    use oven_app::{ApprovalMode, PermissionProfile};

    let mut ui = Ui::with_reduced_motion(cx, true);
    ui.cx.simulate_accessibility_activation();
    let mut commands = ui.capture_commands(|s, _, _| {
        s.frame.levels.permissions.settings.profile = PermissionProfile::Native;
        s.frame.levels.permissions.settings.approval = ApprovalMode::Never;
    });
    for lang in Locale::ALL {
        ui.step(|d, _, cx| {
            cx.set_global(lang);
            d.lang = lang;
        });
        ui.click("mode");
        let tree = fixture::a11y_tree(&mut ui.cx);
        let labels = fixture::a11y_labels(&tree);
        for (label, value) in [
            (Key::PermissionProfile, Key::ProjectNative),
            (Key::PermissionMore, Key::PermissionNever),
        ] {
            let summary = format!("{} · {}", lang.get(label), lang.get(value));
            assert!(labels.contains(&summary.as_str()), "{summary}");
        }
        ui.press_and_settle("up enter");
        ui.assert_visible(&["permission-approval", "permission-project"]);
        ui.press_and_settle("down enter");
        ui.assert_visible(&["permission-on-request", "permission-never"]);
        ui.press_and_settle("enter");
        assert!(ui.visible("permission-approval"));
        ui.press_and_settle("enter");
        assert!(ui.visible("permission-modes"));
        ui.press_and_settle("escape");
    }
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn temporary_grants_follow_the_live_session(cx: &mut TestAppContext) {
    use oven_app::PermissionProfile;

    let mut ui = Ui::new(cx);
    let mut commands = ui.capture_commands(|s, _, _| {
        s.frame.levels.permissions.host_exception_allowed = true;
    });
    ui.click("mode");
    assert!(!ui.visible("permission-grants"));
    ui.update_frame(|f| f.levels.permissions.settings.allow_host_exception = true);
    ui.click("permission-grants");
    ui.assert_visible(&["permission-host", "permission-revoke-all"]);
    ui.click("permission-back");
    ui.update_frame(|f| {
        let p = &mut f.levels.permissions;
        p.settings.allow_host_exception = false;
        p.settings.profile = PermissionProfile::FullAccess;
    });
    ui.click("permission-grants");
    ui.assert_visible(&["permission-revoke-full", "permission-revoke-all"]);
    ui.assert_hidden(&["permission-host"]);
    ui.click("permission-back");
    ui.press_and_settle("up");
    ui.update_frame(|f| f.levels.permissions.settings.profile = PermissionProfile::Workspace);
    ui.assert_hidden(&["permission-grants"]);
    ui.press_and_settle("up enter");
    assert!(ui.visible("permission-approval"));
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn sandbox_details_explain_the_failed_check_without_sending_a_command(cx: &mut TestAppContext) {
    use crate::desktop::{Key, Locale, permissions::workspace_hint};
    use oven_app::{SandboxIssue, SandboxStatus};

    let mut ui = Ui::with_size(cx, crate::minimum_size());
    let mut commands = ui.capture_commands(|s, _, _| {
        s.frame
            .levels
            .permissions
            .set_sandbox_status(SandboxStatus::Failed);
    });
    ui.click("sandbox-details");
    for (issue, hint) in [
        (
            Some(SandboxIssue::PowerShellUi),
            Key::PermissionSandboxPowerShell,
        ),
        (Some(SandboxIssue::WindowsPsec), Key::PermissionSandboxPsec),
        (
            Some(SandboxIssue::LinuxLoopback),
            Key::PermissionSandboxLoopback,
        ),
        (
            Some(SandboxIssue::LoopbackListener),
            Key::PermissionSandboxListener,
        ),
        (
            Some(SandboxIssue::PermissionDenied),
            Key::PermissionSandboxDenied,
        ),
        (None, Key::PermissionRepair),
    ] {
        ui.session(|s, _, _| {
            s.frame.levels.permissions.sandbox_issue = issue;
            if issue.is_some() {
                assert_eq!(workspace_hint(&s.frame.levels), hint);
            }
            let menu = s.permission_menu.as_ref().unwrap();
            for lang in Locale::ALL {
                let rows = menu.rows(s, lang);
                let current = rows.iter().find(|r| r.id == "permission-current").unwrap();
                assert_eq!(current.label, lang.get(Key::ProjectFilesOnly));
                let description = current.description.as_deref().unwrap();
                assert!(description.contains(lang.get(hint)));
                assert_eq!(
                    description.contains("OVEN_MXC_WINDOWS_CONTAINER_UI=1"),
                    issue == Some(SandboxIssue::PowerShellUi)
                );
            }
        });
        assert!(ui.visible("permission-current"));
        assert!(!ui.visible("permission-host"));
    }
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn native_is_a_project_choice_and_can_be_restricted_for_just_this_session(cx: &mut TestAppContext) {
    use crate::desktop::{Key, Locale, permissions::profile_key};
    use oven_app::PermissionProfile;
    let mut ui = Ui::new(cx);
    let mut commands = ui.capture_commands(|s, _, _| {
        s.frame.levels.permissions.settings.profile = PermissionProfile::Native;
        s.frame.levels.ask_restricted = true;
        assert_eq!(profile_key(PermissionProfile::Native), Key::ProjectNative);
    });
    ui.click("mode");
    ui.click("permission-info");
    ui.session(|s, _, _| {
        let menu = s.permission_menu.as_ref().unwrap();
        for lang in Locale::ALL {
            let rows = menu.rows(s, lang);
            let current = rows.iter().find(|r| r.id == "permission-current").unwrap();
            assert_eq!(current.label, lang.get(Key::ProjectNative));
            assert!(
                current
                    .description
                    .as_ref()
                    .unwrap()
                    .contains(lang.get(Key::PermissionNativeAsk))
            );
        }
    });
    ui.click("permission-back");
    ui.click("permission-access");
    assert!(ui.visible("permission-native"));
    assert!(!ui.visible("permission-full"));
    ui.click("permission-native");
    assert!(commands.try_recv().is_err());
    ui.click("permission-workspace");
    fixture::assert_slash(&mut commands, "permissions", "workspace");
    assert!(commands.try_recv().is_err());
}

fn host_requests(cx: &mut TestAppContext) -> (Ui, mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let commands = ui.capture_commands(|s, _, _| {
        s.frame.levels.permissions.host_exception_allowed = true;
    });
    ui.click("mode");
    assert!(!ui.visible("permission-grants"));
    ui.click("permission-info");
    assert!(ui.visible("permission-host"));
    (ui, commands)
}

#[gpui::test]
fn host_requests_recheck_queued_child_and_controller_changes(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = host_requests(cx);
    for status in [
        NodeStatus::Pending,
        NodeStatus::Running {
            turn_id: TurnId::next(),
        },
    ] {
        ui.update_frame(|frame| {
            frame.set_background_agent("background", status);
        });
        ui.click("permission-host");
        assert!(commands.try_recv().is_err());
    }
    ui.update_frame(|frame| {
        frame.levels.subagents = Default::default();
        frame.queued_inputs = Arc::new(vec![fixture::deferred(InputId::next(), "pending", None)]);
    });
    ui.click("permission-host");
    assert!(commands.try_recv().is_err());
    ui.update_frame(|frame| {
        frame.queued_inputs = Default::default();
        frame.levels.session.read_only = true;
        frame.levels.permissions.controller_epoch += 1;
        frame.levels.permissions.sandbox_probed = true;
    });
    ui.assert_hidden(&["permission-host", "sandbox-details"]);
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn host_requests_never_arm_host_review_in_plan_or_ask(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = host_requests(cx);
    for planning in [true, false] {
        ui.update_frame(|frame| {
            frame.levels.planning = planning;
            frame.levels.ask_restricted = !planning;
        });
        ui.click("permission-host");
        assert!(commands.try_recv().is_err(), "plan={planning}");
    }
    ui.update_frame(|frame| {
        frame.levels.ask_restricted = false;
    });
    ui.click("permission-host");
    fixture::assert_slash(&mut commands, "permissions", "host-once");
    assert!(commands.try_recv().is_err());
}
