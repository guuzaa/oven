// Run from a logged-in macOS desktop. See docs/startup.md.
import AppKit
import Foundation

let rounds = 12
let idleSeconds = 5
let apps = ["Oven", "DeepSeek Harness"]
let files = FileManager.default
// The default macOS temporary path plus a UUID exceeds the Unix socket limit.
let root = URL(fileURLWithPath: "/private/tmp/oven-bench-\(UUID())", isDirectory: true)
try files.createDirectory(at: root, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
defer { try? files.removeItem(at: root) }

struct Sample: Codable {
    let app: String
    let windowMs: Double
    let rssKiB: Int
    let processes: Int
}

struct Report: Codable {
    let date: String
    let macOS: String
    let chip: String
    let ramGiB: Int
    let versions: [String: String]
    let idleSeconds: Int
    let samples: [Sample]
}

func output(_ path: String, _ arguments: [String], environment: [String: String]? = nil) throws -> String {
    let task = Process()
    task.executableURL = URL(fileURLWithPath: path)
    task.arguments = arguments
    task.environment = environment
    let pipe = Pipe()
    task.standardOutput = pipe
    try task.run()
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    task.waitUntilExit()
    guard task.terminationStatus == 0 else { throw BenchError.failed(path) }
    return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
}

enum BenchError: Error { case failed(String) }

func visible(_ pid: pid_t) -> Bool {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                              kCGNullWindowID) as? [[String: Any]] ?? []
    return windows.contains { window in
        guard window[kCGWindowOwnerPID as String] as? Int32 == pid,
              window[kCGWindowLayer as String] as? Int == 0,
              let alpha = window[kCGWindowAlpha as String] as? Double, alpha > 0,
              let bounds = window[kCGWindowBounds as String] as? [String: Double] else { return false }
        return bounds["Width", default: 0] >= 400 && bounds["Height", default: 0] >= 300
    }
}

func memory(_ pid: pid_t, _ home: URL) throws -> (Int, Set<pid_t>) {
    let ps = try output("/bin/ps", ["-axo", "pid=,ppid=,rss="])
    let rows = ps.split(separator: "\n").map { $0.split(separator: " ").compactMap { Int($0) } }
    var ids: Set<pid_t> = [pid]
    let server = home.appendingPathComponent(".oven/run/pid")
    if files.fileExists(atPath: server.path) {
        let value = try String(contentsOf: server, encoding: .utf8)
        guard let serverPID = pid_t(value.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            throw BenchError.failed("Invalid server PID")
        }
        ids.insert(serverPID)
    }
    var previous = 0
    while ids.count != previous {
        previous = ids.count
        for row in rows where row.count == 3 && ids.contains(pid_t(row[1])) {
            ids.insert(pid_t(row[0]))
        }
    }
    let members = rows.filter { $0.count == 3 && ids.contains(pid_t($0[0])) }
    guard members.count == ids.count else { throw BenchError.failed("Missing process") }
    return (members.reduce(0) { $0 + $1[2] }, ids)
}

func measure(_ name: String, _ bundle: Bundle) throws -> Sample {
    let home = root.appendingPathComponent(name)
    try files.createDirectory(at: home, withIntermediateDirectories: true)
    let task = Process()
    task.executableURL = bundle.executableURL
    task.currentDirectoryURL = home
    let environment = ["HOME": home.path, "CFFIXED_USER_HOME": home.path,
                       "DSH_HOME": home.appendingPathComponent(".dsh").path,
                       "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "SHELL": "/bin/zsh"]
    task.environment = environment
    if name == "DeepSeek Harness" {
        task.arguments = ["--user-data-dir=\(home.path)/electron"]
    }
    task.standardOutput = FileHandle.nullDevice
    task.standardError = FileHandle.nullDevice
    // Desktop leaves its server running. Stop only the isolated profile after sampling.
    func stopServer() throws {
        guard name == "Oven", files.fileExists(atPath: home.appendingPathComponent(".oven/run/pid").path) else {
            return
        }
        let cli = bundle.bundleURL.appendingPathComponent("Contents/Helpers/oven")
        _ = try output(cli.path, ["stop-server"], environment: environment)
    }
    let start = ProcessInfo.processInfo.systemUptime
    try task.run()
    let pid = task.processIdentifier
    var stopped = false
    defer {
        if task.isRunning { kill(pid, SIGTERM) }
        if !stopped { try? stopServer() }
    }
    while !visible(pid) {
        guard task.isRunning, ProcessInfo.processInfo.systemUptime - start < 30 else {
            throw BenchError.failed("No visible window for \(name)")
        }
        Thread.sleep(forTimeInterval: 0.005)
    }
    let ms = (ProcessInfo.processInfo.systemUptime - start) * 1000
    Thread.sleep(forTimeInterval: Double(idleSeconds))
    guard task.isRunning, visible(pid) else { throw BenchError.failed("Window closed for \(name)") }
    let (rss, ids) = try memory(pid, home)
    // Signal only the main process so Electron can shut down its own helpers.
    kill(pid, SIGTERM)
    for _ in 0..<200 {
        if !task.isRunning && !stopped {
            try stopServer()
            stopped = true
        }
        if stopped && ids.allSatisfy({ kill($0, 0) != 0 }) {
            return Sample(app: name, windowMs: (ms * 10).rounded() / 10, rssKiB: rss, processes: ids.count)
        }
        Thread.sleep(forTimeInterval: 0.1)
    }
    throw BenchError.failed("Processes still running for \(name) \(ids.filter { kill($0, 0) == 0 })")
}

var versions = [String: String]()
var bundles = [String: Bundle]()
for name in apps {
    let localBuild = name == "Oven" ? ProcessInfo.processInfo.environment["OVEN_APP"] : nil
    guard let bundle = Bundle(path: localBuild ?? "/Applications/\(name).app"),
          let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String,
          let id = bundle.bundleIdentifier,
          NSRunningApplication.runningApplications(withBundleIdentifier: id).isEmpty else {
        throw BenchError.failed("Install and quit \(name) first")
    }
    bundles[name] = bundle
    versions[name] = version
}
var samples = [Sample]()
for round in 0...rounds {
    for name in round.isMultiple(of: 2) ? apps : apps.reversed() {
        let sample = try measure(name, bundles[name]!)
        FileHandle.standardError.write(Data("Round \(round) \(sample)\n".utf8))
        if round > 0 { samples.append(sample) }
    }
}
let day = ISO8601DateFormatter()
day.timeZone = .current
day.formatOptions = [.withFullDate]
let report = try Report(date: day.string(from: Date()),
                        macOS: output("/usr/bin/sw_vers", ["-productVersion"]),
                        chip: output("/usr/sbin/sysctl", ["-n", "machdep.cpu.brand_string"]),
                        ramGiB: Int(ProcessInfo.processInfo.physicalMemory >> 30),
                        versions: versions, idleSeconds: idleSeconds, samples: samples)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
print(String(decoding: try encoder.encode(report), as: UTF8.self))
