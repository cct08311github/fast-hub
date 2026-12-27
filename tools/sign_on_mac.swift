// Signs releases with a key that stays in the Secure Enclave of this Mac. Needs macOS 14 or newer.
//
//   swiftc tools/sign_on_mac.swift -o sign_on_mac
//   sign_on_mac create <key file>    makes a key and prints its public key (never replaces a file)
//   sign_on_mac public <key file>    prints the public key again
//   sign_on_mac sign <key file>      the "command that signs" of make_release.py: bytes in, DER signature out
//
// The key file only holds what the Secure Enclave of this Mac needs to use the key; no other Mac can use it.
// Every signature is approved with Touch ID or the password, and only releases are signed, so that the prompt
// can say what is being signed.
import CryptoKit
import Foundation
import LocalAuthentication
import Security

struct Failure: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

typealias Key = SecureEnclave.P256.Signing.PrivateKey
let mostKeyBytes = 4096

func systemFailure(_ what: String) -> Failure { Failure("\(what): \(String(cString: strerror(errno)))") }

func output(_ data: Data) throws { try FileHandle.standardOutput.write(contentsOf: data) }

func printPublicKey(_ key: Key) throws {
    let hex = key.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
    try output(Data((hex + "\n").utf8))
}

func load(_ path: String, _ context: LAContext? = nil) throws -> Key {
    let file = open(path, O_RDONLY)
    guard file >= 0 else { throw systemFailure("cannot open \(path)") }
    defer { close(file) }
    var buffer = [UInt8](repeating: 0, count: mostKeyBytes + 1)  // one more, to see that a file is too large
    var size = 0
    while size < buffer.count {
        let count = buffer.withUnsafeMutableBytes { read(file, $0.baseAddress.map { $0 + size }, $0.count - size) }
        if count == 0 { break }
        if count < 0 && errno == EINTR { continue }
        guard count > 0 else { throw systemFailure("cannot read \(path)") }
        size += count
    }
    guard size <= mostKeyBytes else { throw Failure("\(path) is too large to be a key file") }
    return try Key(dataRepresentation: Data(buffer[..<size]), authenticationContext: context)
}

// Writes a file that must not exist yet, readable only by the owner. A part of a file is removed again.
func store(_ data: Data, at path: String) throws {
    let file = open(path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard file >= 0 else { throw systemFailure("cannot create \(path)") }
    var isOpen = true, isStored = false
    defer {
        if isOpen { close(file) }
        if !isStored { unlink(path) }
    }
    try data.withUnsafeBytes { bytes in
        var done = 0
        while done < bytes.count {
            let count = write(file, bytes.baseAddress.map { $0 + done }, bytes.count - done)
            if count < 0 && errno == EINTR { continue }
            guard count > 0 else { throw systemFailure("cannot write \(path)") }
            done += count
        }
    }
    guard fsync(file) == 0 else { throw systemFailure("cannot save \(path)") }
    isOpen = false
    guard close(file) == 0 else { throw systemFailure("cannot close \(path)") }
    isStored = true
}

func create(_ path: String) throws {
    // A key in software could be copied, so there is no other way.
    guard SecureEnclave.isAvailable else { throw Failure("this Mac has no Secure Enclave") }
    var error: Unmanaged<CFError>?
    guard let access = SecAccessControlCreateWithFlags(
        nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .userPresence], &error)
    else {
        let reason = error.map { "\($0.takeRetainedValue())" } ?? "no reason given"
        throw Failure("cannot set who may use the key: \(reason)")
    }
    let key = try Key(accessControl: access)
    try store(key.dataRepresentation, at: path)
    let stored = try load(path)
    guard stored.publicKey.x963Representation == key.publicKey.x963Representation else {
        throw Failure("\(path) does not give back the key that was made")
    }
    try printPublicKey(stored)
}

// Checked byte by byte: in a regular expression, $ also matches in front of a last line break.
func isPlain(_ text: String, _ allowed: (UInt8) -> Bool) -> Bool {
    (1...20).contains(text.utf8.count) && text.utf8.allSatisfy(allowed)
}

func sign(_ path: String) throws {
    let data = try FileHandle.standardInput.readToEnd() ?? Data()
    let firstLine = Data("fast-release-1\n".utf8)
    guard data.starts(with: firstLine),
          let list = try? JSONSerialization.jsonObject(with: Data(data.dropFirst(firstLine.count))) as? [String: Any],
          let product = list["product"] as? String, let version = list["version"] as? String,
          isPlain(product, { (65...90).contains($0) || (97...122).contains($0) }),  // A-Z, a-z
          isPlain(version, { (48...57).contains($0) || $0 == 46 })  // 0-9 and the dot
    else { throw Failure("this is not a release, so it is not signed") }

    let context = LAContext()
    context.localizedReason = "簽署 \(product) \(version) 的發佈檔"
    context.touchIDAuthenticationAllowableReuseDuration = 0  // every signature is approved on its own
    let key = try load(path, context)
    let signature = try key.signature(for: data)
    guard key.publicKey.isValidSignature(signature, for: data) else {
        throw Failure("the signature does not fit the public key")
    }
    try output(signature.derRepresentation)
}

let commands: [String: (String) throws -> Void] = [
    "create": create,
    "public": { try printPublicKey(load($0)) },
    "sign": sign,
]
let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count == 2, let command = commands[arguments[0]] else {
    FileHandle.standardError.write(Data("usage: sign_on_mac create|public|sign <key file>\n".utf8))
    exit(2)
}
do {
    try command(arguments[1])
} catch {
    let message = (error as? Failure)?.message ?? error.localizedDescription
    FileHandle.standardError.write(Data("sign_on_mac: \(message)\n".utf8))
    exit(1)
}
