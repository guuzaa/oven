//! Interactive terminal interface for an open Oven session.

mod core;
mod platform;
mod runtime;
mod widgets;

/// Run the terminal event loop until the user exits or an I/O error occurs.
pub async fn run(app: oven_app::App) -> std::io::Result<()> {
    if let Some(path) = oven_app::dirs::model_cache_path() {
        let _ = tokio::task::spawn_blocking(move || oven_models::load_cache(&path)).await;
    }
    runtime::ui::Ui::new(app).run().await
}
