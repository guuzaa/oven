use super::{Arc, Command, TestAppContext, TurnId, Ui};
use oven_app::{AgentId, Input, InputId, NodeInfo, NodeStatus, QueuedInputView};
use tokio::sync::mpsc;

fn click(ui: &mut Ui, selector: &'static str) {
    let pos = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    ui.cx.simulate_click(pos, Default::default());
}

#[gpui::test]
fn sandbox_details_explain_the_failed_check_without_sending_a_command(cx: &mut TestAppContext) {
    use crate::desktop::{Key, Locale, permissions::workspace_hint};
    use oven_app::{SandboxIssue, SandboxStatus};

    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    let (sender, mut commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| {
        s.tx = sender;
        s.frame
            .levels
            .permissions
            .set_sandbox_status(SandboxStatus::Failed);
    });
    click(&mut ui, "sandbox-details");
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
        assert!(ui.cx.debug_bounds("permission-current").is_some());
        assert!(ui.cx.debug_bounds("permission-host").is_none());
    }
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn native_is_a_project_choice_and_can_be_restricted_for_just_this_session(cx: &mut TestAppContext) {
    use crate::desktop::{Key, Locale, permissions::profile_key};
    use oven_app::PermissionProfile;
    let mut ui = Ui::new(cx);
    let (sender, mut commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| {
        s.tx = sender;
        s.frame.levels.permissions.settings.profile = PermissionProfile::Native;
        s.frame.levels.ask_restricted = true;
        assert_eq!(profile_key(PermissionProfile::Native), Key::ProjectNative);
    });
    click(&mut ui, "mode");
    click(&mut ui, "permission-info");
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
    click(&mut ui, "permission-back");
    click(&mut ui, "permission-access");
    assert!(ui.cx.debug_bounds("permission-native").is_some());
    assert!(ui.cx.debug_bounds("permission-full").is_none());
    click(&mut ui, "permission-native");
    assert!(commands.try_recv().is_err());
    click(&mut ui, "permission-workspace");
    assert!(matches!(commands.try_recv(), Ok(Command::Submit{
        input: Input::Slash { name, args },
    }) if name=="permissions" && args=="workspace"));
    assert!(commands.try_recv().is_err());
}

fn grants(cx: &mut TestAppContext) -> (Ui, mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let (sender, commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| {
        s.tx = sender;
        s.frame.levels.permissions.host_exception_allowed = true;
    });
    click(&mut ui, "mode");
    click(&mut ui, "permission-grants");
    assert!(ui.cx.debug_bounds("permission-host").is_some());
    (ui, commands)
}

#[gpui::test]
fn open_grants_rechecks_queued_child_and_controller_changes(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = grants(cx);
    for status in [
        NodeStatus::Pending,
        NodeStatus::Running {
            turn_id: TurnId::next(),
        },
    ] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.subagents = Arc::new(vec![NodeInfo {
                id: AgentId(42),
                dialog: Default::default(),
                name: "explore#1".into(),
                role: "explore".into(),
                label: "background".into(),
                background: true,
                parent: frame.levels.agent_id,
                status,
                usage: Default::default(),
                tool_calls: 0,
                steps: 0,
                started_at: 0,
                finished_at: None,
            }]);
            s.update(frame, cx);
        });
        click(&mut ui, "permission-host");
        assert!(commands.try_recv().is_err());
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.subagents = Default::default();
        frame.queued_inputs = Arc::new(vec![QueuedInputView {
            id: InputId::next(),
            label: "pending".into(),
            deferred: true,
            delivery: None,
        }]);
        s.update(frame, cx);
    });
    click(&mut ui, "permission-host");
    assert!(commands.try_recv().is_err());
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.queued_inputs = Default::default();
        frame.levels.session.read_only = true;
        frame.levels.permissions.controller_epoch += 1;
        frame.levels.permissions.sandbox_probed = true;
        s.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("permission-host").is_none());
    assert!(ui.cx.debug_bounds("sandbox-details").is_none());
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn open_grants_never_arms_host_review_in_plan_or_ask(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = grants(cx);
    for planning in [true, false] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.planning = planning;
            frame.levels.ask_restricted = !planning;
            s.update(frame, cx);
        });
        click(&mut ui, "permission-host");
        assert!(commands.try_recv().is_err(), "plan={planning}");
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.ask_restricted = false;
        s.update(frame, cx);
    });
    click(&mut ui, "permission-host");
    assert!(matches!(commands.try_recv(), Ok(Command::Submit{
        input: Input::Slash { name, args },
    }) if name=="permissions" && args=="host-once"));
    assert!(commands.try_recv().is_err());
}
