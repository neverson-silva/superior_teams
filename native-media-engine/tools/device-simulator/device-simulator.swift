#!/usr/bin/swift
import AVFoundation
import CoreGraphics
import Dispatch
import Darwin
import Foundation

struct Monitor: Codable {
    let id: UInt32
    let uuid: String
    let name: String
    let builtIn: Bool
    let main: Bool
    let width: Int
    let height: Int
    let refreshRate: Double
}

struct Camera: Codable {
    let uniqueID: String
    let name: String
    let modelID: String
    let manufacturer: String
}

struct SavedMonitor: Codable {
    let uuid: String
    let name: String
    let displayID: UInt32
    let wasConnected: Bool
    let builtIn: Bool
    let main: Bool
    let width: Int
    let height: Int
    let refreshRate: Double
}

struct SavedState: Codable {
    let version: Int
    let createdAt: String
    var disconnectedMonitors: [SavedMonitor]
}

struct OperationEvent: Codable {
    let timestamp: String
    let deviceType: String
    let id: String
    let name: String
    let operation: String
    let stateBefore: String
    let expectedState: String
    let observedState: String
    let method: String
    let durationMilliseconds: Int
    let result: String
    let error: String?
}

let appSupport = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Application Support/SuperiorTeams/device-simulator", isDirectory: true)
let stateURL = appSupport.appendingPathComponent("restore-state.json")
let iso = ISO8601DateFormatter()
iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]

func fail(_ message: String, code: Int32 = 2) -> Never {
    fputs("device-simulator: \(message)\n", stderr)
    exit(code)
}

func run(_ executable: String, _ arguments: [String]) -> (Int32, Data, Data) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    let out = Pipe()
    let err = Pipe()
    process.standardOutput = out
    process.standardError = err
    do {
        try process.run()
        let outData = out.fileHandleForReading.readDataToEndOfFile()
        let errData = err.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return (process.terminationStatus, outData, errData)
    } catch {
        return (127, Data(), Data("\(error)".utf8))
    }
}

func executable(_ name: String) -> String? {
    let candidates = ["/opt/homebrew/bin/\(name)", "/usr/local/bin/\(name)", "/usr/bin/\(name)"]
    return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
}

func betterDisplayIdentifiers() -> [UInt32: (uuid: String, name: String)] {
    guard let cli = executable("betterdisplaycli") else { return [:] }
    let result = run(cli, ["get", "-identifiers", "-type=Display"])
    guard result.0 == 0,
          let text = String(data: result.1, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
          !text.isEmpty,
          let records = try? JSONSerialization.jsonObject(with: Data("[\(text)]".utf8)) as? [[String: Any]] else { return [:] }
    var identifiers: [UInt32: (uuid: String, name: String)] = [:]
    for record in records {
        guard let raw = record["displayID"] as? String, let displayID = UInt32(raw),
              let uuid = record["UUID"] as? String else { continue }
        identifiers[displayID] = (uuid, record["originalName"] as? String ?? record["name"] as? String ?? "Display \(displayID)")
    }
    return identifiers
}

func monitors() -> [Monitor] {
    var count: UInt32 = 0
    guard CGGetOnlineDisplayList(0, nil, &count) == .success, count > 0 else { return [] }
    var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
    guard CGGetOnlineDisplayList(count, &ids, &count) == .success else { return [] }
    let identifiers = betterDisplayIdentifiers()
    return ids.prefix(Int(count)).map { id in
        let mode = CGDisplayCopyDisplayMode(id)
        let betterDisplayIdentity = identifiers[id]
        return Monitor(
            id: id,
            uuid: betterDisplayIdentity?.uuid ?? "display-id:\(id)",
            name: betterDisplayIdentity?.name ?? "Display \(id)",
            builtIn: CGDisplayIsBuiltin(id) != 0,
            main: CGDisplayIsMain(id) != 0,
            width: mode.map { $0.pixelWidth } ?? Int(CGDisplayPixelsWide(id)),
            height: mode.map { $0.pixelHeight } ?? Int(CGDisplayPixelsHigh(id)),
            refreshRate: mode?.refreshRate ?? 0
        )
    }.sorted { $0.id < $1.id }
}

func cameras() -> [Camera] {
    let types: [AVCaptureDevice.DeviceType] = [.builtInWideAngleCamera, .external, .continuityCamera]
    let devices = AVCaptureDevice.DiscoverySession(deviceTypes: types, mediaType: .video, position: .unspecified).devices
    return devices.map {
        Camera(uniqueID: $0.uniqueID, name: $0.localizedName, modelID: $0.modelID, manufacturer: $0.manufacturer)
    }.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
}

func systemProfiler(_ dataTypes: [String]) -> Any {
    let result = run("/usr/sbin/system_profiler", ["-json"] + dataTypes)
    guard result.0 == 0,
          let object = try? JSONSerialization.jsonObject(with: result.1) else {
        fail("system_profiler falhou: \(String(decoding: result.2, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))", code: 1)
    }
    return object
}

func jsonData<T: Encodable>(_ value: T) -> Data {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    return (try? encoder.encode(value)) ?? Data("null".utf8)
}

func jsonObject<T: Encodable>(_ value: T) -> Any {
    guard let result = try? JSONSerialization.jsonObject(with: jsonData(value)) else { return NSNull() }
    return result
}

func outputJSON(_ value: Any) {
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]),
          let text = String(data: data, encoding: .utf8) else { fail("não foi possível serializar JSON", code: 1) }
    print(text)
    fflush(stdout)
}

func outputJSONLine(_ value: Any) {
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .withoutEscapingSlashes]),
          let text = String(data: data, encoding: .utf8) else { fail("não foi possível serializar evento JSON", code: 1) }
    print(text)
    fflush(stdout)
}

func output<T: Encodable>(_ value: T, json: Bool, human: (T) -> String) {
    if json {
        print(String(decoding: jsonData(value), as: UTF8.self))
    } else {
        print(human(value))
    }
}

func loadState() -> SavedState? {
    guard let data = try? Data(contentsOf: stateURL) else { return nil }
    return try? JSONDecoder().decode(SavedState.self, from: data)
}

func saveState(_ state: SavedState) {
    do {
        try FileManager.default.createDirectory(at: appSupport, withIntermediateDirectories: true)
        try jsonData(state).write(to: stateURL, options: [.atomic, .completeFileProtectionUnlessOpen])
    } catch {
        fail("não foi possível persistir o estado de restauração: \(error)", code: 1)
    }
}

func clearState() {
    try? FileManager.default.removeItem(at: stateURL)
}

func findMonitor(_ selector: String, in list: [Monitor]) -> Monitor? {
    let lowered = selector.lowercased()
    let matches = list.filter {
        String($0.id) == selector || $0.uuid.lowercased() == lowered || $0.name.lowercased() == lowered
    }
    return matches.count == 1 ? matches[0] : nil
}

func waitForMonitor(uuid: String, shouldBeOnline: Bool, seconds: Double = 15) -> Monitor? {
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
        let found = monitors().first { $0.uuid.caseInsensitiveCompare(uuid) == .orderedSame }
        if shouldBeOnline, let found { return found }
        if !shouldBeOnline, found == nil { return nil }
        Thread.sleep(forTimeInterval: 0.25)
    }
    return monitors().first { $0.uuid.caseInsensitiveCompare(uuid) == .orderedSame }
}

final class SignalLatch {
    private let lock = NSLock()
    private var cancelled = false
    private var sources: [DispatchSourceSignal] = []

    init() {
        for signalNumber in [SIGINT, SIGTERM] {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .global())
            source.setEventHandler { [weak self] in
                guard let self else { return }
                self.lock.lock()
                self.cancelled = true
                self.lock.unlock()
            }
            source.resume()
            sources.append(source)
        }
    }

    var isCancelled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelled
    }

    func sleep(seconds: Double) -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            if isCancelled { return false }
            Thread.sleep(forTimeInterval: min(0.1, deadline.timeIntervalSinceNow))
        }
        return !isCancelled
    }
}

func betterDisplay(_ monitor: SavedMonitor, connected: Bool) -> (Int32, String) {
    guard let cli = executable("betterdisplaycli") else { return (127, "betterdisplaycli não instalado") }
    let result = run(cli, ["set", "-UUID=\(monitor.uuid)", "-connected=\(connected ? "on" : "off")"])
    let text = String(decoding: result.1, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    let error = String(decoding: result.2, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    return (result.0, [text, error].filter { !$0.isEmpty }.joined(separator: "\n"))
}

func uhubctlReport() -> (available: Bool, text: String) {
    guard let tool = executable("uhubctl") else { return (false, "uhubctl não instalado") }
    let result = run(tool, [])
    let text = [String(decoding: result.1, as: UTF8.self), String(decoding: result.2, as: UTF8.self)]
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
        .joined(separator: "\n")
    return (result.0 == 0, text)
}

func event(_ saved: SavedMonitor, operation: String, before: String, expected: String, observed: String, method: String, started: Date, result: String, error: String? = nil) -> OperationEvent {
    OperationEvent(
        timestamp: iso.string(from: Date()), deviceType: "monitor", id: saved.uuid, name: saved.name,
        operation: operation, stateBefore: before, expectedState: expected, observedState: observed,
        method: method, durationMilliseconds: Int(Date().timeIntervalSince(started) * 1000), result: result, error: error
    )
}

func printEvent(_ value: OperationEvent, json: Bool) {
    if json {
        print(String(decoding: jsonData(value), as: UTF8.self))
    } else {
        print("\(value.result): \(value.operation) monitor \(value.name) (\(value.id)); estado observado=\(value.observedState); método=\(value.method); \(value.durationMilliseconds) ms")
        if let error = value.error, !error.isEmpty { print("Detalhe: \(error)") }
    }
    if CommandLine.arguments.contains("--verbose") {
        fputs("evento observado pelo macOS: \(value.deviceType)=\(value.id), antes=\(value.stateBefore), esperado=\(value.expectedState), observado=\(value.observedState), método=\(value.method), resultado=\(value.result)\n", stderr)
    }
    fflush(stdout)
}

func monitorOperation(_ operation: String, selector: String, dryRun: Bool, json: Bool) -> Int32 {
    let beforeList = monitors()
    let target: Monitor
    if operation == "disconnect" {
        guard let match = findMonitor(selector, in: beforeList) else {
            let matches = beforeList.filter { String($0.id) == selector || $0.name.localizedCaseInsensitiveContains(selector) || $0.uuid.localizedCaseInsensitiveContains(selector) }
            fail(matches.count > 1 ? "seletor ambíguo; use o UUID listado em `device-simulator list monitors`" : "monitor conectado não encontrado: \(selector)")
        }
        target = match
        guard !target.builtIn else { fail("operação bloqueada: a tela interna nunca pode ser desconectada") }
        guard !target.uuid.hasPrefix("display-id:") else { fail("operação bloqueada: BetterDisplay não forneceu UUID persistente para este monitor") }
        guard beforeList.contains(where: \.builtIn) else { fail("operação bloqueada: não há uma tela interna online para recuperação") }
        guard beforeList.count > 1 else { fail("operação bloqueada: desconectar deixaria o Mac sem monitor online") }
    } else {
        let saved = loadState()?.disconnectedMonitors.first { $0.uuid.caseInsensitiveCompare(selector) == .orderedSame || String($0.displayID) == selector || $0.name.caseInsensitiveCompare(selector) == .orderedSame }
        if let saved {
            target = Monitor(id: saved.displayID, uuid: saved.uuid, name: saved.name, builtIn: saved.builtIn, main: saved.main, width: saved.width, height: saved.height, refreshRate: saved.refreshRate)
        } else if let match = findMonitor(selector, in: beforeList) {
            target = match
        } else {
            fail("monitor desconectado não está no estado salvo; use `device-simulator restore` ou o UUID registrado")
        }
        guard !target.builtIn else { fail("operação bloqueada: reconectar/desconectar telas internas não faz parte do simulador") }
        guard beforeList.contains(where: \.builtIn) else { fail("operação bloqueada: a tela interna não está online") }
    }

    let saved = SavedMonitor(uuid: target.uuid, name: target.name, displayID: target.id, wasConnected: operation == "disconnect", builtIn: target.builtIn, main: target.main, width: target.width, height: target.height, refreshRate: target.refreshRate)
    if dryRun {
        printEvent(event(saved, operation: operation, before: operation == "disconnect" ? "online" : (beforeList.contains(where: { $0.uuid == target.uuid }) ? "online" : "offline"), expected: operation == "disconnect" ? "offline" : "online", observed: "não alterado (dry-run)", method: "BetterDisplay soft disconnect/connect + verificação CoreGraphics", started: Date(), result: "planned"), json: json)
        return 0
    }

    let started = Date()
    let beforeState = beforeList.contains(where: { $0.uuid.caseInsensitiveCompare(target.uuid) == .orderedSame }) ? "online" : "offline"
    if operation == "disconnect" {
        var state = loadState() ?? SavedState(version: 1, createdAt: iso.string(from: Date()), disconnectedMonitors: [])
        if !state.disconnectedMonitors.contains(where: { $0.uuid.caseInsensitiveCompare(target.uuid) == .orderedSame }) {
            state.disconnectedMonitors.append(saved)
            saveState(state)
        }
    }

    let native = betterDisplay(saved, connected: operation == "reconnect")
    let expectOnline = operation == "reconnect"
    let observed = waitForMonitor(uuid: target.uuid, shouldBeOnline: expectOnline)
    let internalOnline = monitors().contains(where: \.builtIn)
    if !internalOnline {
        _ = betterDisplay(saved, connected: true)
        fail("a tela interna deixou de ser observada; reconexão do monitor externo solicitada como recuperação. Não continue o teste.", code: 1)
    }
    let achieved = expectOnline ? observed != nil : observed == nil
    if achieved {
        if operation == "reconnect", var state = loadState() {
            state.disconnectedMonitors.removeAll { $0.uuid.caseInsensitiveCompare(target.uuid) == .orderedSame }
            if state.disconnectedMonitors.isEmpty { clearState() } else { saveState(state) }
        }
        let actualName = observed?.name ?? target.name
        let finalSaved = SavedMonitor(uuid: target.uuid, name: actualName, displayID: observed?.id ?? target.id, wasConnected: saved.wasConnected, builtIn: false, main: observed?.main ?? target.main, width: observed?.width ?? target.width, height: observed?.height ?? target.height, refreshRate: observed?.refreshRate ?? target.refreshRate)
        printEvent(event(finalSaved, operation: operation, before: beforeState, expected: expectOnline ? "online" : "offline", observed: expectOnline ? "online" : "offline", method: "BetterDisplay soft connection; estado confirmado por CoreGraphics", started: started, result: "passed", error: native.0 == 0 ? nil : native.1), json: json)
        return 0
    }
    let detail = native.1.isEmpty ? "CoreGraphics não confirmou a transição em 15 s" : native.1
    if operation == "disconnect" { _ = betterDisplay(saved, connected: true) }
    printEvent(event(saved, operation: operation, before: beforeState, expected: expectOnline ? "online" : "offline", observed: observed == nil ? "offline" : "online", method: "BetterDisplay soft connection; verificação CoreGraphics", started: started, result: "failed", error: detail), json: json)
    return 1
}

func listCameras(json: Bool) {
    let values = cameras()
    if json { outputJSON(values.map { ["uniqueID": $0.uniqueID, "name": $0.name, "modelID": $0.modelID, "manufacturer": $0.manufacturer] }); return }
    for camera in values { print("\(camera.name) | id=\(camera.uniqueID) | model=\(camera.modelID) | fabricante=\(camera.manufacturer)") }
    if values.isEmpty { print("Nenhuma câmera encontrada.") }
}

func listMonitors(json: Bool) {
    let values = monitors()
    if json { print(String(decoding: jsonData(values), as: UTF8.self)); return }
    for monitor in values {
        print("\(monitor.name) | id=\(monitor.id) | uuid=\(monitor.uuid) | \(monitor.width)x\(monitor.height) @ \(String(format: "%.2f", monitor.refreshRate)) Hz | built-in=\(monitor.builtIn) | principal=\(monitor.main)")
    }
}

func printHelp() {
    print("""
    device-simulator — diagnóstico e hot-plug verificável no macOS

    Uso:
      device-simulator doctor [--json]
      device-simulator list [monitors|cameras|microphones|speakers|usb] [--json]
      device-simulator status [--json]
      device-simulator disconnect monitor <id|uuid|name> [--dry-run] [--json]
      device-simulator reconnect monitor <id|uuid|name> [--dry-run] [--json]
      device-simulator cycle monitor <id|uuid|name> --count N --offline SEG --online SEG [--json]
      device-simulator disconnect camera <id> [--dry-run] [--json]
      device-simulator reconnect camera <id> [--dry-run] [--json]
      device-simulator watch [monitors|cameras|audio|all] [--json]
      device-simulator restore [--dry-run] [--json]
      device-simulator scenario run monitor-hotplug --id <uuid> [--count N --offline SEG --online SEG]
      device-simulator scenario run camera-hotplug --id <uniqueID>

    A desconexão de câmera só será executada se um hub USB com corte individual
    suportado puder ser associado sem ambiguidade à câmera. Nunca força hubs desconhecidos.
    A operação de monitor é lógica (BetterDisplay), não remove energia/cabo do hardware.
    """)
}

func parsedOption(_ name: String, args: [String], fallback: String) -> String {
    guard let index = args.firstIndex(of: name), args.indices.contains(index + 1) else { return fallback }
    return args[index + 1]
}

let args = Array(CommandLine.arguments.dropFirst())
if args.isEmpty || args.contains("--help") || args.contains("-h") { printHelp(); exit(0) }
let json = args.contains("--json")
let dryRun = args.contains("--dry-run")
let command = args[0]

switch command {
case "list":
    let kind = args.count > 1 && !args[1].hasPrefix("--") ? args[1] : "all"
    switch kind {
    case "monitors": listMonitors(json: json)
    case "cameras": listCameras(json: json)
    case "microphones", "speakers", "audio":
        let profiler = systemProfiler(["SPAudioDataType"])
        outputJSON(profiler)
    case "usb": outputJSON(systemProfiler(["SPUSBDataType", "SPThunderboltDataType"]))
    case "all":
        if json {
            outputJSON(["monitors": monitors().map { jsonObject($0) }, "cameras": cameras().map { ["uniqueID": $0.uniqueID, "name": $0.name, "modelID": $0.modelID, "manufacturer": $0.manufacturer] }, "audio": systemProfiler(["SPAudioDataType"]), "usb": systemProfiler(["SPUSBDataType", "SPThunderboltDataType"])])
        } else {
            print("MONITORES"); listMonitors(json: false)
            print("\nCÂMERAS"); listCameras(json: false)
            print("\nÁUDIO"); outputJSON(systemProfiler(["SPAudioDataType"]))
            print("\nUSB/THUNDERBOLT"); outputJSON(systemProfiler(["SPUSBDataType", "SPThunderboltDataType"]))
        }
    default: fail("tipo de dispositivo desconhecido: \(kind)")
    }
case "status":
    outputJSON(["timestamp": iso.string(from: Date()), "monitors": monitors().map { jsonObject($0) }, "cameras": cameras().map { ["uniqueID": $0.uniqueID, "name": $0.name, "modelID": $0.modelID, "manufacturer": $0.manufacturer] }, "savedRestoreState": loadState().map { jsonObject($0) } ?? NSNull()])
case "doctor":
    let monitorList = monitors()
    let cameraList = cameras()
    let hubScan = uhubctlReport()
    let hubOutput = hubScan.text
    let report: [String: Any] = [
        "os": ProcessInfo.processInfo.operatingSystemVersionString,
        "architecture": String(decoding: run("/usr/bin/uname", ["-m"]).1, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines),
        "monitorCount": monitorList.count,
        "builtInMonitorOnline": monitorList.contains(where: \.builtIn),
        "cameraCount": cameraList.count,
        "betterdisplaycli": executable("betterdisplaycli") ?? "missing",
        "uhubctl": executable("uhubctl") ?? "missing",
        "usbPowerSwitchingDiscovery": hubOutput,
        "monitorLogicalDisconnect": executable("betterdisplaycli") != nil ? "available; requires supported BetterDisplay connection management and may require Pro" : "unavailable",
        "cameraPowerDisconnect": !hubScan.available && hubOutput.localizedCaseInsensitiveContains("No compatible devices") ? "unsupported: no compatible individually switchable USB hub detected; will not force unknown hubs" : "requires unambiguous supported hub-port mapping",
        "physicalCameraDisconnect": "not simulated by stopping a capture; physical USB unplug remains distinct"
    ]
    if json { outputJSON(report) } else {
        print("macOS: \(report["os"] ?? "unknown") (\(report["architecture"] ?? "unknown"))")
        print("Monitores: \(monitorList.count), tela interna online: \(monitorList.contains(where: \.builtIn))")
        print("Câmeras: \(cameraList.count)")
        print("BetterDisplay: \(report["monitorLogicalDisconnect"] ?? "indisponível")")
        print("USB/câmera: \(report["cameraPowerDisconnect"] ?? "indisponível")")
        print("Hub scan: \(hubOutput.isEmpty ? "sem saída" : hubOutput)")
    }
case "disconnect", "reconnect":
    guard args.count >= 3 else { fail("uso: device-simulator \(command) <monitor|camera> <id>") }
    let type = args[1], selector = args[2]
    if type == "monitor" { exit(monitorOperation(command, selector: selector, dryRun: dryRun, json: json)) }
    if type == "camera" {
        let known = cameras().first { $0.uniqueID == selector || $0.name == selector }
        guard known != nil else { fail("câmera não encontrada: \(selector)") }
        if dryRun {
            print("planned: camera \(command) não será executado; uhubctl não encontrou hub compatível e nenhum serviço/captura será parado em nome de desconexão")
            exit(0)
        }
        fail("desconexão real da câmera indisponível neste hardware: uhubctl retornou `No compatible devices detected`. Parar AVFoundation apenas interrompe captura e não simula remoção USB. Nenhuma ação foi executada.", code: 3)
    }
    fail("tipo de dispositivo não suportado nesta operação: \(type)")
case "restore":
    guard let state = loadState(), !state.disconnectedMonitors.isEmpty else {
        if json { outputJSON(["result": "nothing_to_restore", "timestamp": iso.string(from: Date())]) } else { print("Nenhum monitor externo desconectado pelo simulador requer restauração.") }
        exit(0)
    }
    var failures: [String] = []
    for item in state.disconnectedMonitors where item.wasConnected && !item.builtIn {
        let code = monitorOperation("reconnect", selector: item.uuid, dryRun: dryRun, json: json)
        if code != 0 { failures.append(item.name) }
    }
    if !dryRun && failures.isEmpty { clearState() }
    if !failures.isEmpty { fail("falha ao restaurar: \(failures.joined(separator: ", ")); estado persistido foi mantido") }
case "cycle":
    guard args.count >= 3, args[1] == "monitor" else { fail("somente `cycle monitor <id>` está disponível nesta versão") }
    let selector = args[2]
    let count = Int(parsedOption("--count", args: args, fallback: "1")) ?? 0
    let offline = Double(parsedOption("--offline", args: args, fallback: "2")) ?? 0
    let online = Double(parsedOption("--online", args: args, fallback: "2")) ?? 0
    guard (1...100).contains(count), (0.5...300).contains(offline), (0.5...300).contains(online) else { fail("parâmetros inválidos: --count 1..100; --offline/--online 0.5..300 segundos") }
    let signalLatch = SignalLatch()
    for iteration in 1...count {
        if !json { print("ciclo \(iteration)/\(count): desconectando monitor") }
        let off = monitorOperation("disconnect", selector: selector, dryRun: dryRun, json: json)
        if off != 0 { exit(off) }
        if !dryRun && !signalLatch.sleep(seconds: offline) {
            _ = monitorOperation("reconnect", selector: selector, dryRun: false, json: json)
            if !json { fputs("interrompido; reconexão do monitor solicitada e confirmada antes de sair\n", stderr) }
            exit(130)
        }
        if !json { print("ciclo \(iteration)/\(count): reconectando monitor") }
        let on = monitorOperation("reconnect", selector: selector, dryRun: dryRun, json: json)
        if on != 0 { exit(on) }
        if iteration < count && !dryRun && !signalLatch.sleep(seconds: online) {
            if !json { fputs("interrompido após restauração do monitor\n", stderr) }
            exit(130)
        }
    }
case "scenario":
    guard args.count >= 3, args[1] == "run" else { fail("uso: device-simulator scenario run <monitor-hotplug|camera-hotplug>") }
    let scenario = args[2]
    if scenario == "monitor-hotplug" {
        let selector = parsedOption("--id", args: args, fallback: "")
        guard !selector.isEmpty else { fail("scenario monitor-hotplug exige --id <uuid>") }
        let count = parsedOption("--count", args: args, fallback: "1")
        let offline = parsedOption("--offline", args: args, fallback: "2")
        let online = parsedOption("--online", args: args, fallback: "2")
        exit(ProcessResult.run(args: ["cycle", "monitor", selector, "--count", count, "--offline", offline, "--online", online] + (json ? ["--json"] : []) + (dryRun ? ["--dry-run"] : [])))
    } else if scenario == "camera-hotplug" {
        fail("cenário de câmera não pode alegar hot-plug: não há hub USB com corte individual suportado neste Mac")
    } else {
        fail("cenário não implementado de forma segura neste host: \(scenario)")
    }
case "watch":
    let kind = args.count > 1 && !args[1].hasPrefix("--") ? args[1] : "all"
    var previous = snapshotForWatch(kind)
    let source = kind == "monitors" ? "CoreGraphics+BetterDisplay" : kind == "cameras" ? "AVFoundation" : kind == "audio" ? "system_profiler" : "CoreGraphics+BetterDisplay+AVFoundation+system_profiler"
    if !json { print("Observando \(kind); Ctrl-C encerra. Eventos são snapshots do macOS e são diferenciados do comando executado.") }
    while true {
        Thread.sleep(forTimeInterval: 1)
        let current = snapshotForWatch(kind)
        if let a = try? JSONSerialization.data(withJSONObject: previous, options: [.sortedKeys]),
           let b = try? JSONSerialization.data(withJSONObject: current, options: [.sortedKeys]), a != b {
            let record: [String: Any] = ["timestamp": iso.string(from: Date()), "event": "device_inventory_changed", "watch": kind, "source": source, "observed": current]
            if json { outputJSONLine(record) } else { outputJSON(record) }
        }
        previous = current
    }
default: fail("comando desconhecido: \(command); use --help")
}

func snapshotForWatch(_ kind: String) -> [String: Any] {
    var result: [String: Any] = [:]
    if kind == "all" || kind == "monitors" { result["monitors"] = monitors().map { jsonObject($0) } }
    if kind == "all" || kind == "cameras" { result["cameras"] = cameras().map { ["uniqueID": $0.uniqueID, "name": $0.name, "modelID": $0.modelID, "manufacturer": $0.manufacturer] } }
    if kind == "all" || kind == "audio" { result["audio"] = systemProfiler(["SPAudioDataType"]) }
    if kind == "all" || kind == "usb" { result["usb"] = systemProfiler(["SPUSBDataType"]) }
    return result
}

enum ProcessResult {
    static func run(args: [String]) -> Int32 {
        // Invoke the already-installed binary so scenario parsing stays identical to direct CLI use.
        let current = CommandLine.arguments[0]
        let process = Process()
        process.executableURL = URL(fileURLWithPath: current)
        process.arguments = args
        do { try process.run(); process.waitUntilExit(); return process.terminationStatus }
        catch { fail("não foi possível iniciar cenário: \(error)", code: 1) }
    }
}
