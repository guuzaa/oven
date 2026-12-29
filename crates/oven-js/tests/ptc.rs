use oven_js::{init_plugin_processes, ptc};
use serde_json::json;
use std::{fs, time::Duration};
use tokio::sync::Barrier;

#[path = "../../../tests/ptc_home.rs"]
mod ptc_home;

fn main() {
    init_plugin_processes();
    if (ptc::SUPPORTED || cfg!(windows)) && ptc_home::enter() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let path = ptc::user_config().unwrap();
                let mut builder = fs::DirBuilder::new();
                let mut file = fs::OpenOptions::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
                    builder.mode(0o700);
                    file.mode(0o600);
                }
                builder
                    .recursive(false)
                    .create(path.parent().unwrap())
                    .unwrap();
                assert_eq!(ptc::configured().unwrap(), ptc::Isolation::Auto);
                assert_eq!(ptc::available(), ptc::SUPPORTED);
                file.write(true).create_new(true).open(&path).unwrap();
                fs::write(&path, "[ptc]\nisolation='required'").unwrap();
                assert_eq!(ptc::available(), ptc::SUPPORTED);
                #[cfg(windows)]
                denied().await;
                fs::write(&path, "[ptc]\nisolation='typo'").unwrap();
                assert!(ptc::configured().is_err());
                assert_eq!(ptc::available(), ptc::SUPPORTED);
                fs::write(&path, "[ptc]\nisolation='process'").unwrap();
                let old = ptc::ProcessConsent::read().unwrap();
                assert!(old.valid());
                replace("required");
                replace("process");
                assert!(!old.valid());
                assert!(ptc::ProcessConsent::read().unwrap().valid());
                check().await;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
                    assert_eq!(
                        ptc::configured().unwrap_err().kind(),
                        std::io::ErrorKind::PermissionDenied
                    );
                }
                #[cfg(windows)]
                revoked().await;
            });
    }
}

#[cfg(windows)]
async fn denied() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let error = ptc::run("return 1", &[], |_, _| async { unreachable!() })
        .await
        .unwrap_err();
    assert!(error.contains("authorized isolation"));
    for input in [b"".as_slice(), b"OPTC\x01\x00", b"\0\0\0\x04null"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--oven-ptc-worker")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let reply: serde_json::Value = serde_json::from_slice(&output.stdout[4..]).unwrap();
        assert!(
            reply["Done"]["Err"]
                .as_str()
                .unwrap()
                .contains("authorization")
        );
    }
    println!("PTC_PROCESS_STARTUP_DENIAL_VERIFIED");
}

fn replace(preference: &str) {
    use std::io::Write;
    let path = ptc::user_config().unwrap();
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    write!(file, "[ptc]\nisolation='{preference}'").unwrap();
    file.persist(path).unwrap();
}

#[cfg(windows)]
async fn revoked() {
    use std::cell::Cell;
    for restore in [true, false] {
        let calls = Cell::new(0);
        let error = ptc::run(
            "await read('a'); return await read('b')",
            &["read"],
            |_, _| {
                calls.set(calls.get() + 1);
                replace("required");
                if restore {
                    replace("process");
                }
                std::future::ready(Ok(json!({})))
            },
        )
        .await
        .unwrap_err();
        assert_eq!(calls.get(), 1);
        assert!(error.contains("authorization"));
        assert_eq!(ptc::available(), restore);
    }
    println!("PTC_PROCESS_STALE_BATCH_DENIED");
    println!("PTC_PROCESS_WORKER_VERIFIED");
}

async fn check() {
    check_single().await;
    check_local_binding().await;
    for code in [
        "const x=1;\nconst y = ;",
        "const x=1;\nthrow Error('oops')",
        "const x=1;\nawait read('bad')",
        "const x=1;\nreturn [1].map(n=>(await 0, n))",
    ] {
        let error = ptc::run(code, &["read"], |_, _| async { Err("missing".into()) })
            .await
            .unwrap_err();
        assert!(error.starts_with("JS line 2:"), "{error}");
    }
    let batch = ptc::run(
        "return await readMany(['a','bad','c'],{limit:2})",
        &["read"],
        |_, args| async move {
            if args["path"] == "bad" {
                Err("denied".into())
            } else {
                Ok(args)
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(
        batch.value,
        json!([{"path":"a","limit":2},{"path":"bad","error":"denied"},{"path":"c","limit":2}])
    );
    assert_eq!(
        ptc::run("return typeof readMany", &["grep"], |_, _| async {
            unreachable!()
        })
        .await
        .unwrap()
        .value,
        "undefined"
    );
    let pending = ptc::run("return await read('slow')", &["read"], |_, _| {
        std::future::pending()
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(100), pending)
            .await
            .is_err()
    );
    let barrier = Barrier::new(2);
    let host = |_: String, args: serde_json::Value| async {
        tokio::time::timeout(Duration::from_secs(3), barrier.wait())
            .await
            .unwrap();
        Ok(args)
    };
    let code = "globalThis.test=1; return await Promise.all([read('foo'),read('bar')])";
    assert_eq!(
        ptc::run(code, &["read"], host).await.unwrap().value,
        json!([{"path":"foo"},{"path":"bar"}])
    );
    let preview = ptc::run("return '界'.repeat(12000)", &[], host)
        .await
        .unwrap();
    assert!(preview.truncated);
    assert_eq!(preview.value["bytes"], 36002);
    assert!(preview.value["preview"].as_str().unwrap().len() <= 512);
    for (code, expected) in [
        ("return await write('oops')", "write"),
        ("return await unknown('x')", "unknown"),
        ("return new ArrayBuffer(16*1024*1024)", "memory"),
        ("return new Promise(()=>{})", "stalled"),
        (
            "return Promise.all(Array.from({length:33},()=>read('x')))",
            "request limit",
        ),
        ("return readMany(Array(33).fill('a'))", "request limit"),
        ("while(true){}", "time limit"),
    ] {
        let error = ptc::run(code, &["read"], host).await.unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    assert_eq!(
        ptc::run(
            "return [typeof test, typeof oven, typeof fetch, typeof process]",
            &[],
            host
        )
        .await
        .unwrap()
        .value,
        json!(vec!["undefined"; 4])
    );
}

async fn check_local_binding() {
    let code = r#"const files = await glob("**/*.py", {limit: 100});
const paths = files.matches;
const wanted = paths.filter(p => /(^|\/)(pricing|invoice|test[^/]*)\.py$|test/i.test(p));
const read = await readMany(wanted.length ? wanted : paths);
return {paths, read};"#;
    let output = ptc::run(code, &["glob", "read"], |name, args| async move {
        match name.as_str() {
            "glob" => Ok(json!({"matches":["pricing.py","invoice.py","test_public.py"]})),
            "read" => Ok(json!({"path":args["path"], "lines":["ok"]})),
            _ => panic!("unexpected request {name}"),
        }
    })
    .await
    .unwrap();
    assert_eq!(output.value["read"].as_array().unwrap().len(), 3);
}

async fn check_single() {
    let reads = ["glob", "grep", "read"];
    let found = ptc::run("return findRead('*.rs', 'fn')", &reads, |name, args| async move {
        match name.as_str() {
            "grep" => {
                assert_eq!(args, json!({"pattern":"fn","include":"*.rs"}));
                Ok(json!({"matches":[{"path":"a.rs"},{"path":"a.rs"},{"path":"b.rs"}],"truncated":false}))
            }
            "read" if args["path"] == "a.rs" => Ok(json!({"lines":["fn a() {}\n","fn b() {}"]})),
            "read" => Err("denied".into()),
            _ => panic!("unexpected request: {name}"),
        }
    }).await.unwrap();
    assert_eq!(
        found.value["files"][0],
        json!({"path":"a.rs","text":"fn a() {}\nfn b() {}"})
    );
    assert_eq!(found.value["files"][1]["path"], "b.rs");
    assert!(
        found.value["files"][1]["error"]
            .as_str()
            .unwrap()
            .contains("denied")
    );
    assert_eq!(found.value["files"].as_array().unwrap().len(), 2);
    let limited = ptc::run("return findRead('*.rs')", &reads, |name, args| async move {
        if name == "glob" {
            assert_eq!(args["limit"], 8);
            return Ok(json!({"matches":["a.rs"],"truncated":true}));
        }
        Ok(json!({"lines":[]}))
    })
    .await
    .unwrap();
    assert_eq!(limited.value["truncated"], true);
    let operations = ["proposeEdits", "applyEdits", "bash"];
    let program = "return editFile('a','old','new','check')";
    for success in [false, true] {
        let edit = ptc::run(program, &operations, |name, args| async move {
            match name.as_str() {
                "proposeEdits" => {
                    assert_eq!(
                        args["edits"],
                        json!([{"path":"a","old_string":"old","new_string":"new"}])
                    );
                    Ok(json!({"proposal":"p"}))
                }
                "applyEdits" => {
                    assert_eq!(args["proposal"], "p");
                    Ok(if success {
                        json!({"requested":1,"verified":1,"failed":[]})
                    } else {
                        json!({"requested":1,"verified":0,"failed":["a"]})
                    })
                }
                "bash" if success => {
                    assert_eq!(args["command"], "check");
                    Ok(json!({"exitCode":7}))
                }
                _ => panic!("unexpected operation {name}"),
            }
        })
        .await
        .unwrap();
        if success {
            assert_eq!(edit.value["test"]["exitCode"], 7);
        } else {
            assert_eq!(edit.value["failed"], json!(["a"]));
        }
    }
    let unavailable = ptc::run(program, &operations[..2], |_, _| async {
        panic!("missing shell should fail before committing")
    })
    .await
    .unwrap_err();
    assert!(unavailable.contains("bash command"), "{unavailable}");
    for (matches, expected) in [
        (json!({"matches":[],"truncated":false}), "No matching files"),
        (json!({"matches":["x"],"truncated":true}), "Narrow the glob"),
    ] {
        let error = ptc::run(
            "return await replaceInFiles({glob:'*.rs',old:'a',new:'b'})",
            &["glob", "proposeEdits", "applyEdits"],
            |name, _| {
                assert_eq!(name, "glob", "unsafe scope reached proposal or commit");
                std::future::ready(Ok(matches.clone()))
            },
        )
        .await
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    for call in ["bash('true')", "createFile('x','abc')"] {
        let code = format!("return Promise.all([read('a'),{call}])");
        let error = ptc::run(&code, &["read", "bash", "createFile"], |_, _| async {
            panic!("mixed batch reached the host")
        })
        .await
        .unwrap_err();
        assert!(error.contains("await each edit or command"), "{error}");
    }
}
