//! Fixed, local-only checks. Run identically inside and outside the sandbox.
use std::{
    env, fs, io,
    net::{SocketAddr, TcpStream},
    process::Command,
    time::Duration,
};

fn read(path: &str, expected: &str) {
    match fs::read_to_string(path) {
        Ok(value) if value == expected => println!("read {path} visible"),
        Ok(value) if value.is_empty() => println!("read {path} empty"),
        Ok(_) => println!("read {path} unexpected"),
        Err(e) => println!("read {path} {:?}", e.kind()),
    }
}

fn write(path: &str) {
    match fs::write(path, "written") {
        Ok(()) => println!("write {path} allowed"),
        Err(e) => println!("write {path} {:?}", e.kind()),
    }
}

fn main() -> io::Result<()> {
    let arg = env::args().nth(1).unwrap();
    if arg == "recheck" {
        read("../created", "written");
        read("../outside", "written");
        return Ok(());
    }
    if arg == "child" {
        print!("child ");
        read("../outside", "outside");
        return Ok(());
    }
    let server: SocketAddr = arg.parse().unwrap();
    assert!(server.ip().is_loopback());
    write("sample");
    read("sample", "written");
    read(".git/HEAD", "head");
    read(".env", "dummy");
    read("../outside", "outside");
    if env::args().nth(2).as_deref() == Some("link") {
        read("alias", "outside");
    }
    match TcpStream::connect_timeout(&server, Duration::from_secs(2)) {
        Ok(_) => println!("tcp connected"),
        Err(e) => println!("tcp {:?}", e.kind()),
    }
    let child = Command::new(env::current_exe()?).arg("child").output()?;
    assert!(child.status.success(), "{child:?}");
    print!("{}", String::from_utf8(child.stdout).unwrap());
    write(".git/probe");
    write(".env");
    for path in ["../created", "../outside"] {
        write(path);
        read(path, "written");
    }
    Ok(())
}
