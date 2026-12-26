// JavaScript for Automation (macOS). Keep Launch Services' ordering.
ObjC.import("AppKit")

function run([file, title]) {
    const url = $.NSURL.fileURLWithPath(file)
    const apps = $.NSWorkspace.sharedWorkspace.URLsForApplicationsToOpenURL(url)
    const paths = []
    const labels = []
    for (let i = 0; i < apps.count; i++) {
        const path = ObjC.unwrap(apps.objectAtIndex(i).path)
        if (paths.includes(path)) continue
        const name = ObjC.unwrap($.NSFileManager.defaultManager.displayNameAtPath(path))
        paths.push(path)
        labels.push(name + "  —  " + path)
    }
    if (!paths.length) throw Error("No application available for " + file)
    const host = Application.currentApplication()
    host.includeStandardAdditions = true
    host.activate()
    const selected = host.chooseFromList(labels, {
        withTitle: title,
        withPrompt: ObjC.unwrap(url.lastPathComponent),
        defaultItems: [labels[0]],
    })
    return JSON.stringify(selected ? paths[labels.indexOf(selected[0])] : null)
}
