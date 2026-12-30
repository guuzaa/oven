use oven_client::{MANAGEMENT_PROTOCOL, SESSION_PROTOCOL, ServerActivity, ServerStatus, wire};
use std::{io, process::ExitCode};

const CHANNEL: &str = if wire::DEVELOPMENT {
    "development"
} else {
    "release"
};

#[tokio::main(flavor = "current_thread")]
pub(super) async fn status(json: bool) -> ExitCode {
    let status = match oven_client::server_status().await {
        Ok(status) => Some(status),
        Err(e)
            if e.downcast_ref::<io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                )
            }) =>
        {
            None
        }
        Err(error) => {
            eprintln!("Cannot inspect the {CHANNEL} Oven server: {error}");
            return ExitCode::FAILURE;
        }
    };
    if json {
        print_json(status.as_ref());
    } else if let Some(status) = status {
        println!("Oven server ({CHANNEL}) is running");
        println!(
            "Session protocol v{} (client v{SESSION_PROTOCOL})",
            status.protocol
        );
        if let Some(activity) = status.activity {
            println!("Management protocol v{MANAGEMENT_PROTOCOL}");
            println!("Clients: {}", activity.clients);
            println!("Sessions: {}", activity.sessions);
            println!("Running scheduled tasks: {}", activity.running_schedules);
            println!("Idle: {}", activity.idle());
        } else {
            println!("Activity unknown. This service did not negotiate a status report.");
        }
    } else {
        println!("Oven server ({CHANNEL}) is not running");
    }
    ExitCode::SUCCESS
}

fn print_json(status: Option<&ServerStatus>) {
    let activity = status.and_then(|s| s.activity.as_ref());
    let report = serde_json::json!({
        "runtime": CHANNEL,
        "running": status.is_some(),
        "expected_protocol": SESSION_PROTOCOL,
        "protocol": status.map(|s| s.protocol),
        "management": activity.map(|_| MANAGEMENT_PROTOCOL),
        "clients": activity.map(|s| s.clients),
        "sessions": activity.map(|s| s.sessions),
        "running_schedules": activity.map(|s| s.running_schedules),
        "idle": activity.map(ServerActivity::idle),
    });
    println!("{report}");
}

#[tokio::main(flavor = "current_thread")]
pub(super) async fn stop() -> ExitCode {
    match oven_client::stop_server().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Cannot stop the {CHANNEL} Oven server: {e}");
            ExitCode::FAILURE
        }
    }
}
