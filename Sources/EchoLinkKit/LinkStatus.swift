// Where links and repeaters are. The directory protocol carries no coordinates, so these come
// from EchoLink's public "Link Status" web page, which lists every -L and -R station whose
// sysop has entered RF details.

import Foundation

public struct LinkInfo: Codable, Hashable, Sendable {
    public var callsign: String
    public var nodeID: Int
    public var latitude: Double
    public var longitude: Double
    public var grid: String
    public var place: String
    public var frequencyMHz: Double?
    public var toneHz: Double?
    public var powerW: Int?
    public var haatM: Int?
    public var antenna: String

    public init(callsign: String, nodeID: Int, latitude: Double, longitude: Double, grid: String = "",
                place: String = "", frequencyMHz: Double? = nil, toneHz: Double? = nil, powerW: Int? = nil,
                haatM: Int? = nil, antenna: String = "") {
        self.callsign = callsign
        self.nodeID = nodeID
        self.latitude = latitude
        self.longitude = longitude
        self.grid = grid
        self.place = place
        self.frequencyMHz = frequencyMHz
        self.toneHz = toneHz
        self.powerW = powerW
        self.haatM = haatM
        self.antenna = antenna
    }

    /// Amateur band name for the link's frequency.
    public var band: String {
        guard let f = frequencyMHz else { return "Not given" }
        switch f {
        case 28..<29.7: return "10 m"
        case 50..<54: return "6 m"
        case 144..<148: return "2 m"
        case 219..<225: return "1.25 m"
        case 420..<450: return "70 cm"
        case 902..<928: return "33 cm"
        case 1240..<1300: return "23 cm"
        default: return "Other"
        }
    }

    public static let bandOrder = ["10 m", "6 m", "2 m", "1.25 m", "70 cm", "33 cm", "23 cm", "Other", "Not given"]
}

public enum LinkStatusPage {
    public static let base = "https://www.echolink.org/links.jsp"

    /// Every station row on one page of the table.
    public static func parse(_ html: String) -> [LinkInfo] {
        let link = try! NSRegularExpression(pattern: #"googleMap\.jsp\?clat=(-?[\d.]+)&clon=(-?[\d.]+)&s=([^|'"]+)\|"#)
        let cell = try! NSRegularExpression(pattern: "<td[^>]*>(.*?)</td>", options: [.dotMatchesLineSeparators, .caseInsensitive])
        var out: [LinkInfo] = []
        for chunk in html.components(separatedBy: "<tr class=\"").dropFirst() {
            let ns = chunk as NSString
            let all = NSRange(location: 0, length: ns.length)
            guard let m = link.firstMatch(in: chunk, range: all),
                  let lat = Double(ns.substring(with: m.range(at: 1))),
                  let lon = Double(ns.substring(with: m.range(at: 2))),
                  abs(lat) <= 90, abs(lon) <= 180 else { continue }
            let cells = cell.matches(in: chunk, range: all).map { clean(ns.substring(with: $0.range(at: 1))) }
            guard cells.count >= 11 else { continue }
            out.append(LinkInfo(callsign: ns.substring(with: m.range(at: 3)).trimmingCharacters(in: .whitespaces),
                                nodeID: Int(cells[2]) ?? 0, latitude: lat, longitude: lon, grid: cells[4],
                                place: cells[5], frequencyMHz: Double(cells[6]), toneHz: Double(cells[7]),
                                powerW: Int(cells[8]), haatM: Int(cells[9]), antenna: cells[10]))
        }
        return out
    }

    /// The `offset` values of the other pages, read from the page links.
    public static func offsets(_ html: String) -> [Int] {
        let re = try! NSRegularExpression(pattern: #"[?&]offset=(\d+)"#)
        let ns = html as NSString
        let found = re.matches(in: html, range: NSRange(location: 0, length: ns.length))
            .compactMap { Int(ns.substring(with: $0.range(at: 1))) }
        return Array(Set(found)).filter { $0 > 0 }.sorted()
    }

    static func clean(_ html: String) -> String {
        var s = html.replacingOccurrences(of: "<br>", with: " ", options: .caseInsensitive)
        s = s.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
        for (entity, text) in ["&nbsp;": " ", "&deg;": "°", "&amp;": "&", "&quot;": "\"", "&#39;": "'", "&lt;": "<", "&gt;": ">"] {
            s = s.replacingOccurrences(of: entity, with: text)
        }
        return s.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Fetch every page, one request at a time.
    public static func fetchAll(session: URLSession = .shared) async throws -> [LinkInfo] {
        func page(_ offset: Int) async throws -> String {
            let url = URL(string: "\(base)?d=2&sel=all&offset=\(offset)")!
            let (data, response) = try await session.data(from: url)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
            return String(decoding: data, as: UTF8.self)
        }
        let first = try await page(0)
        var byCall: [String: LinkInfo] = [:]
        for l in parse(first) { byCall[l.callsign] = l }
        for offset in offsets(first).prefix(40) {
            for l in parse(try await page(offset)) { byCall[l.callsign] = l }
        }
        return byCall.values.sorted { $0.callsign < $1.callsign }
    }
}
