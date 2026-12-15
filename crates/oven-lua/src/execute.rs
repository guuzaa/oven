//! The application and standalone fixture runner use this same coroutine driver.
//! Only the supplied transport may perform host operations.
use crate::{
    Result,
    bundled::{DEFINITIONS, Execution, Step},
    profile::Binding,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub async fn execute<F: Future<Output = Result<Value>> + Send>(
    name: &str,
    binding: Option<&Binding>,
    args: &Value,
    context: &Value,
    cancel: &CancellationToken,
    mut request: impl FnMut(String, Value) -> F,
) -> Result<(String, Option<String>)> {
    let check = || {
        if cancel.is_cancelled() {
            Err("cancelled".to_owned())
        } else {
            Ok(())
        }
    };
    check()?;
    let renderer = binding.and_then(|b| b.renderer.as_ref());
    let raw = renderer.is_some();
    let (execution, mut state, operations) = match binding {
        Some(b) if let Some(script) = &b.script => {
            let (call, step) = script.start(name, args, context, cancel.clone())?;
            (call, step, &b.operations)
        }
        _ => {
            let source = binding.map_or(name, |b| &b.execute);
            let spec = DEFINITIONS
                .get(source)
                .ok_or_else(|| format!("unknown bundled tool {source}"))?;
            let (call, step) = Execution::start(source, args, context, raw)?;
            (call, step, &spec.operations)
        }
    };
    let mut requests = 0;
    loop {
        check()?;
        match state {
            Step::Request(op, input) => {
                requests += 1;
                if requests > oven_plugin::MAX_HOST_REQUESTS {
                    return Err("host request limit exceeded".into());
                }
                if !operations.contains(&op) {
                    return Err(format!("undeclared operation {op}"));
                }
                let data = request(op, input).await?;
                check()?;
                state = execution.resume(&data, raw)?;
            }
            Step::Data(data) => {
                let text =
                    renderer
                        .ok_or("missing formatter")?
                        .render(name, &data, cancel.clone())?;
                return Ok((text, None));
            }
            Step::Finished(output, detail) => return Ok((output, detail)),
        }
    }
}
