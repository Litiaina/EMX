import Foundation

struct WorkspaceAddress: Equatable {
    let home: URL

    private init(_ home: URL) {
        self.home = home
    }

    static func parse(_ input: String) -> WorkspaceAddress? {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let candidate = trimmed.contains("://") ? trimmed : "https://" + trimmed
        guard var parts = httpsComponents(candidate),
              parts.query == nil,
              parts.fragment == nil,
              parts.percentEncodedPath.isEmpty || parts.percentEncodedPath == "/"
        else { return nil }

        parts.scheme = "https"
        parts.host = parts.host?.lowercased()
        if parts.port == 443 { parts.port = nil }
        parts.path = "/"
        guard let url = parts.url else { return nil }
        return WorkspaceAddress(url)
    }

    static func httpsComponents(_ raw: String) -> URLComponents? {
        guard !raw.contains("\\"),
              !raw.unicodeScalars.contains(where: CharacterSet.whitespacesAndNewlines.contains),
              let parts = URLComponents(string: raw),
              parts.scheme?.lowercased() == "https",
              let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil,
              parts.port.map({ (1...65535).contains($0) }) ?? true,
              let authority = raw.components(separatedBy: "://").dropFirst().first?.split(
                whereSeparator: { $0 == "/" || $0 == "?" || $0 == "#" }
              ).first, authority.last != ":",
              parts.url != nil
        else { return nil }
        return parts
    }

    func contains(_ url: URL) -> Bool {
        guard let candidate = Self.httpsComponents(url.absoluteString),
              let saved = URLComponents(url: home, resolvingAgainstBaseURL: false) else {
            return false
        }
        return saved.host?.lowercased() == candidate.host?.lowercased()
            && (saved.port ?? 443) == (candidate.port ?? 443)
    }

    var display: String {
        let host = home.host ?? home.absoluteString
        return home.port.map { host + ":" + String($0) } ?? host
    }
}
