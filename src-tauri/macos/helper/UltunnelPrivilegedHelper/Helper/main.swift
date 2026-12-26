import Foundation
import OSLog
import Darwin

private let machServiceName = "ru.ravel.ultunnel-macos.helper"
private let log = Logger(subsystem: machServiceName, category: "main")

log.info("helper started pid=\(getpid())")

// MARK: - SingBoxRunner

final class SingBoxRunner {
    private let q = DispatchQueue(label: "ru.ravel.ultunnel.helper.singbox")
    private var process: Process?
    private var stdoutPipe: Pipe?
    private var stderrPipe: Pipe?

    private var ring: [String] = []
    private let ringMax = 800

    func tailLogs(maxLines: Int) -> String {
        q.sync {
            let n = max(0, min(maxLines, ring.count))
            return ring.suffix(n).joined(separator: "\n")
        }
    }

    func isRunning() -> (Bool, Int32) {
        q.sync {
            if let p = process, p.isRunning { return (true, p.processIdentifier) }
            return (false, 0)
        }
    }

    func stop() -> String {
        q.sync {
            if let p = process {
                let pid = p.processIdentifier
                if p.isRunning { p.terminate() }

                var waitedMs = 0
                while p.isRunning && waitedMs < 2000 {
                    usleep(50_000); waitedMs += 50
                }
                if p.isRunning { _ = Darwin.kill(pid_t(pid), SIGKILL) }
                p.waitUntilExit()
                process = nil
            }
            var result = "stopped (fallback)"
            if let s = try? String(contentsOfFile: "/var/run/ultunnel-singbox.pid", encoding: .utf8),
            let pid = Int32(s.trimmingCharacters(in: .whitespacesAndNewlines)),
            pid > 1 {
                _ = Darwin.kill(pid, SIGTERM)
                var waitedMs = 0
                while waitedMs < 2000 {
                    if Darwin.kill(pid, 0) != 0 { break } // процесса нет
                    usleep(50_000); waitedMs += 50
                }
                if Darwin.kill(pid, 0) == 0 {
                    _ = Darwin.kill(pid, SIGKILL)
                }
                try? FileManager.default.removeItem(atPath: "/var/run/ultunnel-singbox.pid")
                result = "stopped pid=\(pid)"
            }
            // Не выходим после pid-файла: он может указывать на уже умерший процесс, а sing-box,
            // запущенный прежним экземпляром helper'а (до переустановки), остаётся работать,
            // держит TUN и порт 9090. -U 0 — только root-процессы, пользовательские
            // `sing-box check` не трогаем.
            runCmd("/usr/bin/pkill", ["-TERM", "-U", "0", "-x", "sing-box"])
            usleep(100_000)
            runCmd("/usr/bin/pkill", ["-KILL", "-U", "0", "-x", "sing-box"])
            return result
        }
    }

    func start(singBoxPath: String, configPath: String, extraArgs: [String]) throws -> String {
        try q.sync {
            if let p = process, p.isRunning {
                return "already running (pid=\(p.processIdentifier))"
            }

            guard FileManager.default.isExecutableFile(atPath: singBoxPath) else {
                throw NSError(
                    domain: "SingBoxRunner",
                    code: 2,
                    userInfo: [NSLocalizedDescriptionKey: "sing-box not executable or not found: \(singBoxPath)"]
                )
            }
            guard FileManager.default.fileExists(atPath: configPath) else {
                throw NSError(
                    domain: "SingBoxRunner",
                    code: 3,
                    userInfo: [NSLocalizedDescriptionKey: "config not found: \(configPath)"]
                )
            }

            let p = Process()
            p.executableURL = URL(fileURLWithPath: singBoxPath)

            var args: [String] = ["run", "-c", configPath]
            args.append(contentsOf: extraArgs)
            p.arguments = args

            // launchd часто стартует с пустым окружением
            p.environment = [
                "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                "HOME": "/var/root"
            ]

            let out = Pipe()
            let err = Pipe()
            stdoutPipe = out
            stderrPipe = err
            p.standardOutput = out
            p.standardError = err

            func attachReader(_ pipe: Pipe, prefix: String) {
                pipe.fileHandleForReading.readabilityHandler = { [weak self] fh in
                    let data = fh.availableData
                    if data.isEmpty { return }
                    if let s = String(data: data, encoding: .utf8) {
                        self?.appendLog(prefix: prefix, text: s)
                    } else {
                        self?.appendLog(prefix: prefix, text: "<non-utf8 \(data.count) bytes>")
                    }
                }
            }
            attachReader(out, prefix: "OUT")
            attachReader(err, prefix: "ERR")

            p.terminationHandler = { [weak self] proc in
                self?.appendLog(prefix: "PROC", text: "terminated status=\(proc.terminationStatus) reason=\(proc.terminationReason.rawValue)")
                self?.q.async {
                    self?.process = nil
                    self?.stdoutPipe?.fileHandleForReading.readabilityHandler = nil
                    self?.stderrPipe?.fileHandleForReading.readabilityHandler = nil
                    self?.stdoutPipe = nil
                    self?.stderrPipe = nil
                }
            }

            try p.run()
            process = p
            try? "\(p.processIdentifier)".write(
                toFile: "/var/run/ultunnel-singbox.pid",
                atomically: true,
                encoding: .utf8
            )
            appendLog(prefix: "PROC", text: "started pid=\(p.processIdentifier) exe=\(singBoxPath) args=\(args)")
            return "started pid=\(p.processIdentifier)"
        }
    }

    private func appendLog(prefix: String, text: String) {
        q.async {
            let normalized = text.replacingOccurrences(of: "\r", with: "")
            let lines = normalized
            .split(separator: "\n", omittingEmptySubsequences: false)
            .map { "[\(prefix)] \($0)" }

            for l in lines { self.ring.append(l) }

            if self.ring.count > self.ringMax {
                self.ring.removeFirst(self.ring.count - self.ringMax)
            }
        }
    }

    private func runCmd(_ path: String, _ args: [String]) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = args
        do {
            try p.run()
            p.waitUntilExit()
        } catch {
            // игнор — это fallback
        }
    }
}

// MARK: - JSON utils

private func decodeArgsJson(_ s: String) -> [String] {
    let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.isEmpty { return [] }

    guard let data = trimmed.data(using: .utf8) else { return [] }

    do {
        let obj = try JSONSerialization.jsonObject(with: data, options: [])
        if let arr = obj as? [String] { return arr }
        return []
    } catch {
        return []
    }
}

// MARK: - Autostart utils

private func runCapture(_ path: String, _ args: [String]) throws -> (Int32, String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = args

    let out = Pipe()
    let err = Pipe()
    p.standardOutput = out
    p.standardError = err

    try p.run()
    p.waitUntilExit()

    let outStr = String(data: out.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    let errStr = String(data: err.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    return (p.terminationStatus, (outStr + errStr).trimmingCharacters(in: .whitespacesAndNewlines))
}

private func plistXml(label: String, appExecPath: String) -> String {
    """
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
      <key>Label</key>
      <string>\(label)</string>

      <key>ProgramArguments</key>
      <array>
        <string>\(appExecPath)</string>
      </array>

      <key>RunAtLoad</key>
      <true/>

      <key>KeepAlive</key>
      <false/>

      <key>ProcessType</key>
      <string>Interactive</string>

      <key>StandardOutPath</key>
      <string>/tmp/\(label).out.log</string>
      <key>StandardErrorPath</key>
      <string>/tmp/\(label).err.log</string>
    </dict>
    </plist>
    """
}

// MARK: - System DNS

/// Подмена системного DNS на время работы VPN. На macOS DNS часто указывает на роутер
/// (192.168.x.x): запросы к нему идут по маршруту локальной сети мимо TUN, и если роутер
/// или провайдер блокирует домены (NXDOMAIN), сайты не открываются, хотя туннель работает.
/// Прежние настройки каждого сетевого сервиса сохраняются в файл и возвращаются при
/// остановке VPN, а также при старте helper'а (после падения приложения или перезагрузки).
final class SystemDns {
    private let q = DispatchQueue(label: "ru.ravel.ultunnel.helper.dns")
    private let backupDir = "/Library/Application Support/ru.ravel.ultunnel-macos"
    private var backupPath: String { backupDir + "/dns-backup.json" }
    private let networksetup = "/usr/sbin/networksetup"

    var hasBackup: Bool { FileManager.default.fileExists(atPath: backupPath) }

    private func services() -> [String] {
        guard let (_, out) = try? runCapture(networksetup, ["-listallnetworkservices"]) else { return [] }
        return out.split(separator: "\n").dropFirst()            // первая строка — пояснение про '*'
            .map { String($0).trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.hasPrefix("*") }          // '*' — выключенный сервис
    }

    private func currentServers(_ service: String) -> [String] {
        guard let (code, out) = try? runCapture(networksetup, ["-getdnsservers", service]), code == 0 else { return [] }
        if out.contains("aren't any DNS Servers") { return [] }
        return out.split(separator: "\n")
            .map { String($0).trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.contains(" ") }
    }

    private func apply(_ service: String, _ servers: [String]) -> Bool {
        let args = ["-setdnsservers", service] + (servers.isEmpty ? ["Empty"] : servers)
        let r = try? runCapture(networksetup, args)
        return r?.0 == 0
    }

    private func flushCache() {
        _ = try? runCapture("/usr/bin/dscacheutil", ["-flushcache"])
        _ = try? runCapture("/usr/bin/killall", ["-HUP", "mDNSResponder"])
    }

    func set(_ servers: [String]) -> (Int32, String) {
        q.sync {
            let list = services()
            if list.isEmpty { return (1, "no network services found") }
            // Бэкап пишем только если его ещё нет: после падения в нём лежат исходные
            // настройки, а не наши 198.18.0.x.
            if !hasBackup {
                var backup: [String: [String]] = [:]
                for svc in list { backup[svc] = currentServers(svc) }
                do {
                    try FileManager.default.createDirectory(atPath: backupDir, withIntermediateDirectories: true)
                    let data = try JSONSerialization.data(withJSONObject: backup, options: [.prettyPrinted, .sortedKeys])
                    try data.write(to: URL(fileURLWithPath: backupPath), options: .atomic)
                } catch {
                    return (2, "cannot save DNS backup: \(error)")
                }
            }
            var failed: [String] = []
            for svc in list where !apply(svc, servers) { failed.append(svc) }
            flushCache()
            log.info("system DNS set to \(servers.joined(separator: ","), privacy: .public) on \(list.count - failed.count) services")
            if failed.count == list.count { return (3, "networksetup failed for all services") }
            return (0, failed.isEmpty ? "ok" : "ok, failed: \(failed.joined(separator: ", "))")
        }
    }

    func restore() -> (Int32, String) {
        q.sync {
            guard let data = FileManager.default.contents(atPath: backupPath) else { return (0, "nothing to restore") }
            guard let backup = (try? JSONSerialization.jsonObject(with: data)) as? [String: [String]] else {
                try? FileManager.default.removeItem(atPath: backupPath)
                return (1, "DNS backup is corrupted, removed")
            }
            let existing = Set(services())
            var failed: [String] = []
            for (svc, servers) in backup where existing.contains(svc) {
                if !apply(svc, servers) { failed.append(svc) }
            }
            try? FileManager.default.removeItem(atPath: backupPath)
            flushCache()
            log.info("system DNS restored for \(backup.count) services")
            return (failed.isEmpty ? 0 : 2, failed.isEmpty ? "restored" : "restore failed: \(failed.joined(separator: ", "))")
        }
    }
}

// MARK: - XPC Helper

final class Helper: NSObject, UltunnelPrivilegedHelperProtocol {
    private let runner = SingBoxRunner()
    private let dns = SystemDns()

    override init() {
        super.init()
        // helper стартует при загрузке системы и после падения: если остался бэкап DNS,
        // а sing-box не запущен — VPN не работает, возвращаем пользователю его DNS.
        if dns.hasBackup && !runner.isRunning().0 {
            let (_, msg) = dns.restore()
            log.info("startup DNS restore: \(msg, privacy: .public)")
        }
    }

    @objc(setSystemDns:reply:)
    func setSystemDns(_ servers: String, reply: @escaping (Int32, String) -> Void) {
        let list = servers.split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        if list.isEmpty || list.contains(where: { $0.rangeOfCharacter(from: CharacterSet(charactersIn: "0123456789abcdefABCDEF.:").inverted) != nil }) {
            reply(1, "invalid DNS server list: \(servers)")
            return
        }
        let (code, msg) = dns.set(list)
        reply(code, msg)
    }

    @objc(restoreSystemDnsWithReply:)
    func restoreSystemDnsWithReply(_ reply: @escaping (Int32, String) -> Void) {
        let (code, msg) = dns.restore()
        reply(code, msg)
    }

    @objc(pingWithReply:)
    func pingWithReply(_ reply: @escaping (String) -> Void) {
        reply("pong (pid=\(getpid()))")
    }

    @objc(startSingBox:configPath:argsJson:reply:)
    func startSingBox(
    _ singBoxPath: String,
    configPath: String,
    argsJson: String,
    reply: @escaping (Int32, String) -> Void
    ) {
        let extraArgs = decodeArgsJson(argsJson)
        do {
            let msg = try runner.start(singBoxPath: singBoxPath, configPath: configPath, extraArgs: extraArgs)
            reply(0, msg)
        } catch {
            let logs = runner.tailLogs(maxLines: 120)
            reply(1, "failed: \(error)\nLast logs:\n\(logs)")
        }
    }

    @objc(stopSingBoxWithReply:)
    func stopSingBoxWithReply(_ reply: @escaping (Int32, String) -> Void) {
        let msg = runner.stop()
        // VPN остановлен — DNS через TUN больше не отвечает, возвращаем прежний.
        _ = dns.restore()
        reply(0, msg)
    }

    @objc(statusWithReply:)
    func statusWithReply(_ reply: @escaping (Bool, Int32) -> Void) {
        let (running, pid) = runner.isRunning()
        reply(running, pid)
    }

    @objc(setAutostart:appPath:uid:reply:)
    func setAutostart(_ enabled: Bool, appPath: String, uid: Int32, reply: @escaping (Int32, String) -> Void) {
        let label = "ru.ravel.ultunnel" // LaunchAgent label (НЕ label helper)

        do {
            // HOME пользователя по uid (правильно)
            guard let pw = getpwuid(uid_t(uid)), let dirC = pw.pointee.pw_dir else {
                reply(1, "getpwuid failed for uid=\(uid)")
                return
            }
            let homePath = String(cString: dirC)

            let launchAgentsDir = "\(homePath)/Library/LaunchAgents"
            let plistPath = "\(launchAgentsDir)/\(label).plist"

            try FileManager.default.createDirectory(atPath: launchAgentsDir, withIntermediateDirectories: true)
            // Helper работает от root: гарантируем, что папка ~/Library/LaunchAgents
            // принадлежит пользователю, иначе пользовательские приложения ловят EACCES.
            _ = try? runCapture("/usr/sbin/chown", ["\(uid):staff", launchAgentsDir])
            _ = try? runCapture("/bin/chmod", ["755", launchAgentsDir])

            // Проверьте имя бинаря внутри .app (может отличаться!)
            let appExec = "\(appPath)/Contents/MacOS/ultunnel-desktop"

            if enabled {
                if !FileManager.default.isExecutableFile(atPath: appExec) {
                    reply(2, "app executable not found or not executable: \(appExec)")
                    return
                }

                let xml = plistXml(label: label, appExecPath: appExec)

                if FileManager.default.fileExists(atPath: plistPath),
                let existing = try? String(contentsOfFile: plistPath, encoding: .utf8),
                existing == xml {
                    let result = try? runCapture("/bin/launchctl", [
                        "asuser", "\(uid)", "/bin/launchctl", "print", "gui/\(uid)/\(label)"
                    ])
                    let status = result?.0 ?? 1

                    if status == 0 {
                        reply(0, "autostart already enabled")
                        return
                    }
                }
                try xml.write(toFile: plistPath, atomically: true, encoding: .utf8)

                _ = try? runCapture("/usr/sbin/chown", ["\(uid):staff", plistPath])
                _ = try? runCapture("/bin/chmod", ["644", plistPath])

                _ = try? runCapture("/bin/launchctl", ["asuser", "\(uid)", "/bin/launchctl", "bootout", "gui/\(uid)", plistPath])

                let (stB, outB) = try runCapture("/bin/launchctl", ["asuser", "\(uid)", "/bin/launchctl", "bootstrap", "gui/\(uid)", plistPath])
                if stB != 0 {
                    reply(3, "bootstrap failed: \(outB)")
                    return
                }

                reply(0, "autostart enabled")
            } else {
                _ = try? runCapture("/bin/launchctl", ["asuser", "\(uid)", "/bin/launchctl", "bootout", "gui/\(uid)", plistPath])
                try? FileManager.default.removeItem(atPath: plistPath)
                reply(0, "autostart disabled")
            }
        } catch {
            reply(10, "exception: \(error)")
        }
    }

}

// MARK: - NSXPCListener

final class ListenerDelegate: NSObject, NSXPCListenerDelegate {
    private let helper = Helper()

    func listener(_ listener: NSXPCListener, shouldAcceptNewConnection c: NSXPCConnection) -> Bool {
        c.exportedInterface = NSXPCInterface(with: UltunnelPrivilegedHelperProtocol.self)
        c.exportedObject = helper
        c.resume()
        return true
    }
}

// MARK: - main (ВАЖНО: удерживаем delegate)

let listener = NSXPCListener(machServiceName: machServiceName)
let delegate = ListenerDelegate()          // strong ref
listener.delegate = delegate
listener.resume()

RunLoop.current.run()
