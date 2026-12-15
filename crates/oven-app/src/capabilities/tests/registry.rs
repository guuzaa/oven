use super::*;

#[test]
fn empty_request_mounts_builtin_defaults() {
    let tmp = tempdir::TempDir::new("tools-default").unwrap();
    let reg = ToolRegistry::from_config(tmp.path(), &[]);
    assert!(!reg.is_empty());
    assert_eq!(reg.len(), BUILTIN_TOOLS.len());
    for spec in BUILTIN_TOOLS.iter() {
        assert!(reg.contains(spec.name), "{} missing", spec.name);
        let tool = (spec.make)(tmp.path().to_owned());
        assert_eq!(tool.name(), spec.name);
    }
}

#[test]
fn requested_subset_is_mounted() {
    let tmp = tempdir::TempDir::new("tools-subset").unwrap();
    let reg = ToolRegistry::from_config(tmp.path(), &["bash".to_string()]);
    assert_eq!(reg.names(), vec!["bash"]);
}

#[test]
fn unknown_names_are_skipped() {
    let tmp = tempdir::TempDir::new("tools-unknown").unwrap();
    let reg = ToolRegistry::from_config(
        tmp.path(),
        &["file_read".to_string(), "nope-id".to_string()],
    );
    assert!(reg.contains("file_read"));
    assert!(!reg.contains("nope-id"));
    assert_eq!(reg.len(), 1);
}

#[test]
fn merged_tools_builds_fresh_instances() {
    let tmp = tempdir::TempDir::new("tools-merged").unwrap();
    let reg = ToolRegistry::from_config(tmp.path(), &[]);
    let tools = reg.merged_tools();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    let mut expected: Vec<&str> = BUILTIN_TOOLS.iter().map(|t| t.name).collect();
    names.sort_unstable();
    expected.sort_unstable();
    assert_eq!(names, expected);
}
