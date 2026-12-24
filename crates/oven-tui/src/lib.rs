//! Interactive terminal interface for an open Oven session.

mod core;
mod errors;
mod platform;
mod runtime;
mod widgets;

/// Run the terminal event loop until the user exits or an I/O error occurs.
pub async fn run(app: oven_app::App) -> std::io::Result<()> {
    runtime::ui::Ui::new(app).run().await
}
