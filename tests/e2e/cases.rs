// Each adapter registers these as independent, filterable Rust tests.
use fixture::Step::{AtLimit, Busy, Chat, RateLimited, ReadMissing, Summarize, ToolReply};

const MARKDOWN: &str = "# 一级标题\n> 引用内容\n正常文本";
const REPLY: &str = "Markdown received";

scenario!(markdown, &[Chat(MARKDOWN, REPLY)], |ui| {
    ui.input("# 一级标题")?;
    ui.newline()?;
    ui.input("> 引用内容")?;
    ui.newline()?;
    ui.input("正常文本")?;
    ui.expect_draft(MARKDOWN)?;
    ui.send()?;
    ui.expect_reply(REPLY)
});

scenario!(
    follow_up,
    &[
        Chat("First question", "First answer"),
        Chat("Follow up", "Second answer")
    ],
    |ui| {
        ui.input("First question")?;
        ui.expect_draft("First question")?;
        ui.send()?;
        ui.expect_reply("First answer")?;
        ui.input("Follow up")?;
        ui.expect_draft("Follow up")?;
        ui.send()?;
        ui.expect_reply("Second answer")
    }
);

scenario!(
    provider_error,
    &[
        Chat("Start session", "Session ready"),
        Busy("Failed request"),
        Chat("Failed request", "Service restored"),
    ],
    |ui| {
        ui.input("Start session")?;
        ui.send()?;
        ui.expect_reply("Session ready")?;
        ui.input("Failed request")?;
        ui.send_expect_busy()?;
        ui.retry("Failed request")?;
        ui.expect_reply("Service restored")
    }
);

scenario!(
    provider_retry,
    &[
        RateLimited("Check status"),
        Chat("Check status", "Back online"),
        Chat("Confirm", "All clear"),
    ],
    |ui| {
        ui.input("Check status")?;
        ui.send()?;
        ui.expect_reply("Back online")?;
        ui.input("Confirm")?;
        ui.send()?;
        ui.expect_reply("All clear")
    }
);

scenario!(
    tool_error,
    &[
        ReadMissing("Read missing.txt"),
        ToolReply("The file is missing"),
        Chat("Skip it", "Continuing without that file"),
    ],
    |ui| {
        ui.input("Read missing.txt")?;
        ui.send()?;
        ui.expect_reply("The file is missing")?;
        ui.input("Skip it")?;
        ui.send()?;
        ui.expect_reply("Continuing without that file")
    }
);

const SUMMARY: &str = "Milestone reached. Resume with the release checklist.";

scenario!(
    auto_compact,
    &[
        Chat("Step 1", "Done 1"),
        Chat("Step 2", "Done 2"),
        Chat("Step 3", "Done 3"),
        Chat("Step 4", "Done 4"),
        Chat("Step 5", "Done 5"),
        Chat("Step 6", "Done 6"),
        Chat("Step 7", "Done 7"),
        AtLimit("Step 8", "Done 8"),
        Summarize(SUMMARY),
        Chat("What is next?", "Release checklist"),
    ],
    |ui| {
        for step in 1..=8 {
            ui.input(&format!("Step {step}"))?;
            ui.send()?;
            if step < 8 {
                ui.expect_reply(&format!("Done {step}"))?;
            }
        }
        ui.expect_compacted(SUMMARY)?;
        ui.input("What is next?")?;
        ui.send()?;
        ui.expect_reply("Release checklist")
    }
);
