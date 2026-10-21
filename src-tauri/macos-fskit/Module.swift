import Darwin
import Foundation
import FSKit

/// Read-only FSKit volume. Directory entries come from the ARXSHIP mount
/// service over localhost. This process does not copy Drive files.

private struct DriveSession {
    let port: Int
    let mountID: String
    let token: String
    let uuid: UUID

    static func load(_ resource: FSResource) -> DriveSession? {
        guard let pathResource = resource as? FSPathURLResource else { return nil }
        let url = pathResource.url
        let started = url.startAccessingSecurityScopedResource()
        defer {
            if started { url.stopAccessingSecurityScopedResource() }
        }
        let file = url.appendingPathComponent("session.json")
        guard let data = try? Data(contentsOf: file),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let port = json["port"] as? Int,
              let mountID = json["mount_id"] as? String,
              let token = json["token"] as? String,
              let uuidText = json["volume_uuid"] as? String,
              let uuid = UUID(uuidString: uuidText)
        else { return nil }
        return DriveSession(port: port, mountID: mountID, token: token, uuid: uuid)
    }
}

private final class DriveClient: @unchecked Sendable {
    let port: Int
    let mountID: String
    let token: String

    init(_ session: DriveSession) {
        port = session.port
        mountID = session.mountID
        token = session.token
    }

    func stat(_ path: String) throws -> [String: Any] {
        let (_, body) = try call(target: "/stat?path=\(percent(path))")
        return try jsonObject(body)
    }

    func list(_ path: String) throws -> [[String: Any]] {
        let (_, body) = try call(target: "/list?path=\(percent(path))")
        let object = try jsonObject(body)
        return object["entries"] as? [[String: Any]] ?? []
    }

    func read(_ path: String, start: UInt64, end: UInt64) throws -> Data {
        let (_, body) = try call(target: "/read?path=\(percent(path))&start=\(start)&end=\(end)")
        return body
    }

    private func call(target: String) throws -> (Int, Data) {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        if fd < 0 { throw POSIXError(.EIO) }
        defer { close(fd) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = in_port_t(UInt16(port).bigEndian)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var timeout = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if connected != 0 { throw POSIXError(.EIO) }
        var request = "GET \(target) HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n"
        request += "X-Arxship-Mount: \(mountID)\r\nX-Arxship-Session: \(token)\r\n\r\n"
        try request.utf8CString.dropLast().withUnsafeBytes { raw in
            var sent = 0
            while sent < raw.count {
                let wrote = Darwin.send(fd, raw.baseAddress! + sent, raw.count - sent, 0)
                if wrote <= 0 { throw POSIXError(.EIO) }
                sent += wrote
            }
        }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 16 * 1024)
        while data.count < 2 * 1024 * 1024 {
            let count = Darwin.recv(fd, &buffer, buffer.count, 0)
            if count < 0 { throw POSIXError(.EIO) }
            if count == 0 { break }
            data.append(buffer, count: count)
        }
        guard let headerEnd = data.range(of: Data("\r\n\r\n".utf8)) else { throw POSIXError(.EIO) }
        let header = String(data: data[..<headerEnd.lowerBound], encoding: .utf8) ?? ""
        let status = Int(header.split(separator: " ").dropFirst().first ?? "0") ?? 0
        let body = data[headerEnd.upperBound...]
        if status == 200 { return (status, Data(body)) }
        if status == 404 { throw POSIXError(.ENOENT) }
        if status == 403 { throw POSIXError(.EPERM) }
        if status == 400 { throw POSIXError(.EINVAL) }
        throw POSIXError(.EIO)
    }

    private func jsonObject(_ data: Data) throws -> [String: Any] {
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw POSIXError(.EIO)
        }
        return object
    }

    private func percent(_ path: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return path.addingPercentEncoding(withAllowedCharacters: allowed) ?? ""
    }
}

private final class ArxItem: FSItem {
    let logicalPath: String
    let itemKind: FSItem.ItemType
    let byteSize: UInt64
    let stableID: FSItem.Identifier
    let parentID: FSItem.Identifier

    init(path: String, kind: FSItem.ItemType, size: UInt64, id: FSItem.Identifier, parent: FSItem.Identifier) {
        logicalPath = path
        itemKind = kind
        byteSize = size
        stableID = id
        parentID = parent
        super.init()
    }
}

private func stableIdentifier(_ path: String) -> FSItem.Identifier {
    var hash: UInt64 = 14_695_981_039_346_656_037
    for byte in path.utf8 {
        hash ^= UInt64(byte)
        hash &*= 1_099_511_628_211
    }
    if hash < 100 { hash += 100 }
    return FSItem.Identifier(hash)
}

private final class ArxVolume: FSVolume, FSVolume.Handler, FSVolume.PathConfOperations, FSVolume.ReadWriteHandler, FSVolume.OpenCloseHandler {
    let client: DriveClient
    private let itemsLock = NSLock()
    private var items: [UInt64: ArxItem] = [:]
    private let capabilities: FSVolume.SupportedCapabilities = {
        let value = FSVolume.SupportedCapabilities()
        value.supportsSymbolicLinks = false
        value.supportsHardLinks = false
        value.doesNotSupportSettingFilePermissions = true
        value.doesNotSupportImmutableFiles = true
        value.supports64BitObjectIDs = true
        value.caseFormat = .sensitive
        return value
    }()

    init(session: DriveSession) {
        client = DriveClient(session)
        let container = FSContainerIdentifier(uuid: session.uuid)
        super.init(volumeID: container.volumeIdentifier, volumeName: FSFileName(string: "ARXSHIP Drive"))
    }

    var supportedVolumeCapabilities: FSVolume.SupportedCapabilities { capabilities }
    var volumeStatistics: FSStatFSResult {
        let stats = FSStatFSResult(fileSystemTypeName: "arxship")
        stats.blockSize = 4096
        stats.ioSize = 1024 * 1024
        stats.totalFiles = 1024
        stats.freeFiles = 1024
        return stats
    }
    var maximumLinkCount: Int { 1 }
    var maximumNameLength: Int { 255 }
    var restrictsOwnershipChanges: Bool { true }
    var truncatesLongNames: Bool { false }
    var maximumFileSize: UInt64 { 32 * 1024 * 1024 }

    func activateVolume(options: FSTaskOptions, replyHandler reply: @escaping (FSActivateResult?, (any Error)?) -> Void) {
        let root = ArxItem(path: "", kind: .directory, size: 0, id: .rootDirectory, parent: .rootDirectory)
        remember(root)
        reply(FSActivateResult(rootItem: root), nil)
    }

    func deactivateVolume(options: FSDeactivateOptions, replyHandler reply: @escaping ((any Error)?) -> Void) {
        reply(nil)
    }

    func mount(options: FSTaskOptions, replyHandler reply: @escaping ((any Error)?) -> Void) {
        reply(nil)
    }

    func unmount(replyHandler reply: @escaping () -> Void) {
        reply()
    }

    func synchronize(flags: FSSyncFlags, replyHandler reply: @escaping ((any Error)?) -> Void) {
        reply(nil)
    }

    func lookupItem(named name: FSFileName, in directory: FSItem, context: FSContext, replyHandler reply: @escaping (FSLookupItemResult?, (any Error)?) -> Void) {
        guard let directory = directory as? ArxItem, let text = name.string, !text.isEmpty, !text.contains("\0"), !text.contains("/") else {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        if text == "." {
            reply(lookupResult(directory, name: text), nil)
            return
        }
        if text == ".." {
            reply(lookupResult(directory, name: text), nil)
            return
        }
        let child = directory.logicalPath.isEmpty ? text : "\(directory.logicalPath)/\(text)"
        do {
            let entry = try client.stat(child)
            let item = item(from: entry, path: child, parent: directory.stableID)
            reply(lookupResult(item, name: itemName(entry) ?? text), nil)
        } catch {
            reply(nil, error)
        }
    }

    func reclaimItem(_ item: FSItem, replyHandler reply: @escaping ((any Error)?) -> Void) {
        let reclaimed = item.tryReclaim {}
        if reclaimed, let arx = item as? ArxItem {
            itemsLock.lock()
            items.removeValue(forKey: arx.stableID.rawValue)
            itemsLock.unlock()
        }
        reply(nil)
    }

    func createItem(named name: FSFileName, type: FSItem.ItemType, in directory: FSItem, attributes: FSItem.SetAttributesRequest, context: FSContext, replyHandler reply: @escaping (FSCreateItemResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func createSymbolicLink(named name: FSFileName, in directory: FSItem, attributes: FSItem.SetAttributesRequest, linkContents: FSFileName, context: FSContext, replyHandler reply: @escaping (FSCreateSymlinkResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func createLink(to item: FSItem, named name: FSFileName, in directory: FSItem, context: FSContext, replyHandler reply: @escaping (FSCreateLinkResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func renameItem(_ item: FSItem, inDirectory sourceDirectory: FSItem, named sourceName: FSFileName, to destinationName: FSFileName, inDirectory destinationDirectory: FSItem, overItem: FSItem?, context: FSContext, replyHandler reply: @escaping (FSRenameItemResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func removeItem(_ item: FSItem, named name: FSFileName, from directory: FSItem, context: FSContext, replyHandler reply: @escaping (FSRemoveItemResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func getAttributes(_ desired: FSItem.GetAttributesRequest, of item: FSItem, context: FSContext, replyHandler reply: @escaping (FSGetAttributesResult?, (any Error)?) -> Void) {
        guard let item = item as? ArxItem else {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        reply(FSGetAttributesResult(attributes: attributes(for: item)), nil)
    }

    func setAttributes(_ attributes: FSItem.SetAttributesRequest, on item: FSItem, context: FSContext, replyHandler reply: @escaping (FSSetAttributesResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func enumerateDirectory(_ directory: FSItem, startingAt cookie: FSDirectoryCookie, verifier: FSDirectoryVerifier, attributes requested: FSItem.GetAttributesRequest?, packer: FSDirectoryEntryPacker, context: FSContext, replyHandler reply: @escaping (FSEnumerateDirectoryResult?, (any Error)?) -> Void) {
        guard let directory = directory as? ArxItem else {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        let includeDots = requested == nil
        var rows: [(String, FSItem.ItemType, FSItem.Identifier, FSItem.Attributes?)] = []
        if includeDots {
            rows.append((".", .directory, directory.stableID, nil))
            rows.append(("..", .directory, directory.parentID, nil))
        }
        do {
            for entry in try client.list(directory.logicalPath) {
                guard let name = entry["name"] as? String, !name.isEmpty, !name.contains("/"), !name.contains("\0") else { continue }
                let path = directory.logicalPath.isEmpty ? name : "\(directory.logicalPath)/\(name)"
                let item = item(from: entry, path: path, parent: directory.stableID)
                rows.append((name, item.itemKind, item.stableID, requested == nil ? nil : attributes(for: item)))
            }
        } catch {
            reply(nil, error)
            return
        }
        let start = cookie == FSDirectoryCookie.initial ? 0 : Int(cookie.rawValue)
        if start < 0 || start > rows.count {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        for index in start..<rows.count {
            let row = rows[index]
            let packed = packer.packEntry(name: FSFileName(string: row.0), itemType: row.1, itemID: row.2, nextCookie: FSDirectoryCookie(rawValue: UInt64(index + 1)), attributes: row.3)
            if !packed { break }
        }
        reply(FSEnumerateDirectoryResult(verifier: 1), nil)
    }

    func readSymbolicLink(_ item: FSItem, context: FSContext, replyHandler reply: @escaping (FSReadSymlinkResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EPERM))
    }

    func read(from item: FSItem, at offset: off_t, length: Int, into buffer: FSMutableFileDataBuffer, replyHandler reply: @escaping (FSReadFileResult?, (any Error)?) -> Void) {
        guard let item = item as? ArxItem, item.itemKind == .file, offset >= 0 else {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        if UInt64(offset) >= item.byteSize || length == 0 {
            reply(FSReadFileResult(bytesRead: 0, itemAttributes: attributes(for: item)), nil)
            return
        }
        let start = UInt64(offset)
        let available = item.byteSize - start
        let wanted = min(UInt64(length), available, 1024 * 1024)
        let end = start + wanted - 1
        do {
            let data = try client.read(item.logicalPath, start: start, end: end)
            let copied = buffer.withUnsafeMutableBytes { raw -> Int in
                let count = min(raw.count, data.count)
                data.copyBytes(to: raw.bindMemory(to: UInt8.self), count: count)
                return count
            }
            reply(FSReadFileResult(bytesRead: copied, itemAttributes: attributes(for: item)), nil)
        } catch {
            reply(nil, error)
        }
    }

    func write(contents: Data, to item: FSItem, at offset: off_t, replyHandler reply: @escaping (FSWriteFileResult?, (any Error)?) -> Void) {
        reply(nil, POSIXError(.EROFS))
    }

    func openItem(_ item: FSItem, modes: FSVolume.OpenModes, context: FSContext, replyHandler reply: @escaping ((any Error)?) -> Void) {
        if modes.contains(.write) {
            reply(POSIXError(.EROFS))
            return
        }
        reply(nil)
    }

    func closeItem(_ item: FSItem, modes: FSVolume.OpenModes, context: FSContext, replyHandler reply: @escaping ((any Error)?) -> Void) {
        reply(nil)
    }

    private func remember(_ item: ArxItem) {
        itemsLock.lock()
        items[item.stableID.rawValue] = item
        itemsLock.unlock()
    }

    private func item(from entry: [String: Any], path: String, parent: FSItem.Identifier) -> ArxItem {
        let kind: FSItem.ItemType = (entry["kind"] as? String) == "file" ? .file : .directory
        let size = (entry["size"] as? NSNumber)?.uint64Value ?? 0
        let id = path.isEmpty ? FSItem.Identifier.rootDirectory : stableIdentifier(path)
        let item = ArxItem(path: path, kind: kind, size: size, id: id, parent: parent)
        remember(item)
        return item
    }

    private func itemName(_ entry: [String: Any]) -> String? {
        entry["name"] as? String
    }

    private func lookupResult(_ item: ArxItem, name: String) -> FSLookupItemResult? {
        FSLookupItemResult(foundItem: item, itemName: FSFileName(string: name), itemAttributes: attributes(for: item))
    }

    private func attributes(for item: ArxItem) -> FSItem.Attributes {
        let attributes = FSItem.Attributes()
        attributes.type = item.itemKind
        attributes.mode = item.itemKind == .directory ? 0o555 : 0o444
        attributes.linkCount = item.itemKind == .directory ? 2 : 1
        attributes.size = item.byteSize
        attributes.allocSize = item.byteSize
        attributes.fileID = item.stableID
        attributes.parentID = item.parentID
        attributes.uid = getuid()
        attributes.gid = getgid()
        return attributes
    }
}

final class ArxFileSystem: FSUnaryFileSystem, FSUnaryFileSystemOperations {
    private var scopedURL: URL?

    func probeResource(resource: FSResource, replyHandler reply: @escaping (FSProbeResult?, (any Error)?) -> Void) {
        guard let session = DriveSession.load(resource) else {
            reply(FSProbeResult.notRecognized, nil)
            return
        }
        let container = FSContainerIdentifier(uuid: session.uuid)
        reply(FSProbeResult.usable(name: "ARXSHIP Drive", containerID: container), nil)
    }

    func loadResource(resource: FSResource, options: FSTaskOptions, replyHandler reply: @escaping (FSVolume?, (any Error)?) -> Void) {
        guard let session = DriveSession.load(resource), let pathResource = resource as? FSPathURLResource else {
            reply(nil, POSIXError(.EINVAL))
            return
        }
        if pathResource.url.startAccessingSecurityScopedResource() {
            scopedURL = pathResource.url
        }
        containerStatus = .ready
        reply(ArxVolume(session: session), nil)
    }

    func unloadResource(resource: FSResource, options: FSTaskOptions, replyHandler reply: @escaping ((any Error)?) -> Void) {
        if let scopedURL {
            scopedURL.stopAccessingSecurityScopedResource()
        }
        self.scopedURL = nil
        containerStatus = .notReady(status: POSIXError(.ENOTCONN) as NSError)
        reply(nil)
    }
}

@main
struct ArxExtension: UnaryFileSystemExtension {
    let fileSystem: ArxFileSystem = ArxFileSystem()
}
