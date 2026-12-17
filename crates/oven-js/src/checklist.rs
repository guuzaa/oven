use oven_plugin::checklist::{Checklist, Decision, Phase, Policy};
use rquickjs::{Context, Function, Runtime};

use crate::profile::Todo;
thread_local! {
    static WORKFLOW:Context={
        let runtime=Runtime::new().expect("checklist runtime");
        let context=Context::full(&runtime).expect("checklist context");
        context.with(|ctx|{
            let f:Function=ctx.eval(include_str!("../../../runtime/js/todo.js")).expect("embedded checklist policy");
            ctx.globals().set("decide",f).unwrap();
        });
        context
    };
}
impl Policy for Todo {
    fn evaluate(&self, s: Checklist<'_>) -> Decision<'_> {
        let phase = match s.phase {
            Phase::Begin => "begin",
            Phase::Request => "request",
            Phase::Accepted => "accepted",
            Phase::Round => "round",
        };
        let text: String = WORKFLOW.with(|vm| {
            vm.with(|ctx| {
                let f: Function = ctx.globals().get("decide").unwrap();
                f.call((
                    phase,
                    s.mode == self.mode,
                    s.misses,
                    self.after,
                    vec![
                        s.nonempty,
                        s.finished,
                        s.changed,
                        self.show_changes,
                        self.dismiss_finished,
                    ],
                ))
                .expect("embedded checklist decision")
            })
        });
        let (misses, due, show, dismiss): (u8, bool, bool, bool) =
            serde_json::from_str(&text).unwrap();
        Decision {
            misses,
            show,
            dismiss,
            reminder: due.then(|| {
                self.reminder
                    .as_deref()
                    .unwrap_or(include_str!("../../../runtime/prompts/plan_reminder.md").trim_end())
            }),
        }
    }
}
