use super::{Desktop, Key};
use gpui::Context;

impl Desktop {
    pub(super) fn watch<T: Clone + 'static>(
        mut updates: tokio::sync::watch::Receiver<T>,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |view, cx| {
            while updates.changed().await.is_ok() {
                let value = updates.borrow_and_update().clone();
                if view.update(cx, |s, cx| apply(s, value, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    // Both Tokio join handles and tracked writes return a nested Result.
    // The callback owns any session/request identity checks.
    pub(super) fn on_result<
        T: 'static,
        E: Into<anyhow::Error> + 'static,
        J: Into<anyhow::Error> + 'static,
    >(
        job: impl Future<Output = Result<Result<T, E>, J>> + 'static,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
    ) {
        Self::on_task(
            async move {
                job.await
                    .map_err(Into::into)
                    .and_then(|value| value.map_err(Into::into))
            },
            cx,
            apply,
        );
    }

    pub(super) fn on_config<T: 'static>(
        job: tokio::sync::oneshot::Receiver<Result<T, Key>>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Result<T, Key>, &mut Context<Self>) + 'static,
    ) {
        Self::on_task(
            async move { job.await.unwrap_or(Err(Key::ConfigFailed)) },
            cx,
            apply,
        );
    }

    pub(super) fn on_task<T: 'static>(
        job: impl Future<Output = T> + 'static,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                apply(s, result, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
