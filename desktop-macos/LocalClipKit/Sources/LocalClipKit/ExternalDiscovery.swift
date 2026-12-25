// Discovery fallback (v0.5.0 plan §4.6, M16). Off by default: compiled only
// with the `LOCALCLIP_EXTERNAL_DISCOVERY` flag (SWIFT_ACTIVE_COMPILATION_CONDITIONS).
//
// The core normally discovers through its built-in backend (`dns_sd` on iOS).
// If that misbehaves on real devices, the node is started with
// `discovery: "external"` and this class does the network part instead:
// `NWBrowser` finds `_localclip._tcp` services, `NetService` resolves their
// addresses and advertises ours. Every result is handed to the core
// (`lc_node_external_peer_found` / `_lost`), which applies the same group,
// own-record and version filtering as the built-in backend.

#if LOCALCLIP_EXTERNAL_DISCOVERY
import Foundation
import Network

public final class ExternalDiscovery: NSObject, NetServiceDelegate {
    /// What to advertise (from the core's advertisement JSON).
    public struct Advertisement: Decodable {
        public let instanceName: String
        public let serviceType: String
        public let port: UInt16
        public let txt: [[String]]

        enum CodingKeys: String, CodingKey {
            case instanceName = "instance_name", serviceType = "service_type", port, txt
        }
    }

    /// Called with the core's `ExternalPeer` JSON: `{"txt":{..},"addrs":[..],"port":n}`.
    public var onFound: ((String) -> Void)?
    /// Called with the peer's `did` once its service is gone.
    public var onLost: ((String) -> Void)?
    /// Called once when the system refuses local network access.
    public var onDenied: (() -> Void)?

    private let queue = DispatchQueue(label: "localclip.external-discovery")
    private var browser: NWBrowser?
    private var published: NetService?
    private var resolving: [String: NetService] = [:]
    private var txtByName: [String: [String: String]] = [:]
    private var reported: [String: String] = [:]  // instance name -> did
    private var deniedReported = false

    public func start(advertising ad: Advertisement) {
        let service = NetService(domain: "local.", type: ad.serviceType + ".", name: ad.instanceName, port: Int32(ad.port))
        var record: [String: Data] = [:]
        for pair in ad.txt where pair.count == 2 { record[pair[0]] = Data(pair[1].utf8) }
        service.setTXTRecord(NetService.data(fromTXTRecord: record))
        service.delegate = self
        service.publish()
        published = service

        let params = NWParameters()
        params.includePeerToPeer = false
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: ad.serviceType, domain: "local."), using: params)
        browser.stateUpdateHandler = { [weak self] state in
            if case .waiting(let error) = state, case .dns(let code) = error, code == -65570 {
                self?.reportDenied()
            }
        }
        browser.browseResultsChangedHandler = { [weak self] _, changes in
            self?.apply(changes)
        }
        browser.start(queue: queue)
        self.browser = browser
    }

    public func stop() {
        browser?.cancel()
        browser = nil
        published?.stop()
        published = nil
        DispatchQueue.main.async { [resolving] in resolving.values.forEach { $0.stop() } }
        resolving.removeAll()
    }

    private func reportDenied() {
        guard !deniedReported else { return }
        deniedReported = true
        onDenied?()
    }

    private func apply(_ changes: Set<NWBrowser.Result.Change>) {
        for change in changes {
            switch change {
            case .added(let result), .changed(_, let result, _):
                guard case .service(let name, let type, let domain, _) = result.endpoint else { continue }
                if case .bonjour(let record) = result.metadata {
                    txtByName[name] = record.dictionary
                }
                resolve(name: name, type: type, domain: domain)
            case .removed(let result):
                guard case .service(let name, _, _, _) = result.endpoint else { continue }
                txtByName[name] = nil
                if let did = reported.removeValue(forKey: name) { onLost?(did) }
            default:
                break
            }
        }
    }

    /// NetService needs a run loop: resolve on the main one.
    private func resolve(name: String, type: String, domain: String) {
        DispatchQueue.main.async {
            let service = NetService(domain: domain, type: type, name: name)
            service.delegate = self
            self.queue.async { self.resolving[name] = service }
            service.resolve(withTimeout: 5)
        }
    }

    public func netServiceDidResolveAddress(_ sender: NetService) {
        let addrs = (sender.addresses ?? []).compactMap(Self.ipString)
        let port = sender.port
        let fromRecord = sender.txtRecordData().map { NetService.dictionary(fromTXTRecord: $0) } ?? [:]
        queue.async {
            var txt = self.txtByName[sender.name] ?? [:]
            for (k, v) in fromRecord where txt[k] == nil { txt[k] = String(decoding: v, as: UTF8.self) }
            guard port > 0, !addrs.isEmpty, let did = txt["did"] else { return }
            let json: [String: Any] = ["txt": txt, "addrs": addrs, "port": port]
            guard let data = try? JSONSerialization.data(withJSONObject: json),
                  let s = String(data: data, encoding: .utf8) else { return }
            self.reported[sender.name] = did
            self.onFound?(s)
        }
    }

    public func netService(_ sender: NetService, didNotPublish errorDict: [String: NSNumber]) {
        if errorDict[NetService.errorCode]?.intValue == -65570 { queue.async { self.reportDenied() } }
    }

    public func netService(_ sender: NetService, didNotResolve errorDict: [String: NSNumber]) {
        if errorDict[NetService.errorCode]?.intValue == -65570 { queue.async { self.reportDenied() } }
    }

    /// Numeric IP of a `sockaddr` blob (link-local scope dropped).
    private static func ipString(_ data: Data) -> String? {
        data.withUnsafeBytes { raw -> String? in
            guard let sa = raw.baseAddress?.assumingMemoryBound(to: sockaddr.self) else { return nil }
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            guard getnameinfo(sa, socklen_t(data.count), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0 else { return nil }
            let s = String(cString: host)
            return s.split(separator: "%").first.map(String.init)
        }
    }
}
#endif
