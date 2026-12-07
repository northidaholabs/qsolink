import XCTest
@testable import EchoLinkKit

final class LinkStatusTests: XCTestCase {
    // Two rows in the shape echolink.org/links.jsp served on 2026-12-07.
    let html = """
    <a href="links.jsp?title=&d=2&sel=all&gs=&offset=200">KB4</a>&nbsp;
    <a href="links.jsp?title=&d=2&sel=all&gs=&offset=400">KE4</a>&nbsp;
    <table>
    <tr>
    <th>Call</th>
    </tr>
    <tr class="online">
    <td nowrap><b>
    <a class="online" href="javascript:windowOpener('googleMap.jsp?clat=51.611333333333334&clon=0.5206666666666666&s=G0DEMO-R|51.611333333333334|0.5206666666666666');">G0DEMO-R</a>
    </b></td>
    <td>Sample repeater [0/1000]</td>
    <td align="right">100001</td>
    <td nowrap align="right">51&deg;36.68' N<br>0&deg;31.24' E</td>
    <td><a href='links.jsp?d=2&gs=JO01go&sel=gridsq'>JO01go</a></td>
    <td>Wickford, United Kingdom</td>
    <td align="right">145.238</td>
    <td align="right">110.9</td>
    <td align="right">25</td>
    <td align="right">3</td>
    <td align="right">0dB<br>omni</td>
    <td><font color=green>Online</font></td>
    <td>On @ 1721 [0/1000]</td>
    <td align="right">12/7/2026 17:21</td>
    <tr class="offline">
    <td nowrap><b>
    <a class="offline" href="javascript:windowOpener('googleMap.jsp?clat=-33.39&clon=-70.185&s=CE3DEMO-L|-33.39|-70.185');">CE3DEMO-L</a>
    </b></td>
    <td>Santiago</td>
    <td align="right">100002</td>
    <td nowrap align="right">33&deg;23.40' S<br>70&deg;11.10' W</td>
    <td><a href='x'>FF46vo</a></td>
    <td>Santiago, Chile</td>
    <td align="right">430.063</td>
    <td align="right">&nbsp;</td>
    <td align="right">&nbsp;</td>
    <td align="right">&nbsp;</td>
    <td align="right">&nbsp;<br>&nbsp;</td>
    <td>Offline</td>
    <td></td>
    <td align="right">12/7/2026 17:18</td>
    </table>
    """

    func testParsesRows() {
        let links = LinkStatusPage.parse(html)
        XCTAssertEqual(links.map(\.callsign), ["G0DEMO-R", "CE3DEMO-L"])
        let a = links[0]
        XCTAssertEqual(a.nodeID, 100001)
        XCTAssertEqual(a.latitude, 51.6113, accuracy: 0.0001)
        XCTAssertEqual(a.longitude, 0.5207, accuracy: 0.0001)
        XCTAssertEqual(a.grid, "JO01go")
        XCTAssertEqual(a.place, "Wickford, United Kingdom")
        XCTAssertEqual(a.frequencyMHz, 145.238)
        XCTAssertEqual(a.toneHz, 110.9)
        XCTAssertEqual(a.powerW, 25)
        XCTAssertEqual(a.haatM, 3)
        XCTAssertEqual(a.antenna, "0dB omni")
        XCTAssertEqual(a.band, "2 m")
        let b = links[1]
        XCTAssertEqual(b.latitude, -33.39)
        XCTAssertNil(b.toneHz)
        XCTAssertNil(b.powerW)
        XCTAssertEqual(b.antenna, "")
        XCTAssertEqual(b.band, "70 cm")
    }

    func testFindsOtherPages() {
        XCTAssertEqual(LinkStatusPage.offsets(html), [200, 400])
    }
}
