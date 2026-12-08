//! Where links and repeaters are. The directory protocol carries no coordinates, so these come
//! from EchoLink's public "Link Status" web page, which lists every -L and -R station whose
//! sysop has entered RF details. This module only parses; fetching is left to the application.

pub const BASE_URL: &str = "https://www.echolink.org/links.jsp";

/// The URL of one page of the table.
pub fn page_url(offset: u32) -> String {
    format!("{BASE_URL}?d=2&sel=all&offset={offset}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkInfo {
    pub callsign: String,
    pub node_id: u32,
    pub latitude: f64,
    pub longitude: f64,
    pub grid: String,
    pub place: String,
    pub frequency_mhz: Option<f64>,
    pub tone_hz: Option<f64>,
    pub power_w: Option<u32>,
    pub haat_m: Option<u32>,
    pub antenna: String,
}

pub const BAND_ORDER: [&str; 9] = ["10 m", "6 m", "2 m", "1.25 m", "70 cm", "33 cm", "23 cm", "Other", "Not given"];

impl LinkInfo {
    /// Amateur band name for the link's frequency.
    pub fn band(&self) -> &'static str {
        match self.frequency_mhz {
            None => "Not given",
            Some(f) if (28.0..29.7).contains(&f) => "10 m",
            Some(f) if (50.0..54.0).contains(&f) => "6 m",
            Some(f) if (144.0..148.0).contains(&f) => "2 m",
            Some(f) if (219.0..225.0).contains(&f) => "1.25 m",
            Some(f) if (420.0..450.0).contains(&f) => "70 cm",
            Some(f) if (902.0..928.0).contains(&f) => "33 cm",
            Some(f) if (1240.0..1300.0).contains(&f) => "23 cm",
            Some(_) => "Other",
        }
    }
}

fn between<'a>(s: &'a str, start: &str, end: char) -> Option<(&'a str, &'a str)> {
    let from = s.find(start)? + start.len();
    let len = s[from..].find(end)?;
    Some((&s[from..from + len], &s[from + len..]))
}

fn clean(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.replace("<br>", " ").replace("<BR>", " ").chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    for (entity, plain) in [("&nbsp;", " "), ("&deg;", "°"), ("&amp;", "&"), ("&quot;", "\""), ("&#39;", "'"), ("&lt;", "<"), ("&gt;", ">")] {
        text = text.replace(entity, plain);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every station row on one page of the table.
pub fn parse(html: &str) -> Vec<LinkInfo> {
    let mut out = Vec::new();
    for chunk in html.split("<tr class=\"").skip(1) {
        let Some((lat, rest)) = between(chunk, "googleMap.jsp?clat=", '&') else { continue };
        let Some((lon, rest)) = between(rest, "clon=", '&') else { continue };
        let Some((call, _)) = between(rest, "s=", '|') else { continue };
        let (Ok(latitude), Ok(longitude)) = (lat.parse::<f64>(), lon.parse::<f64>()) else { continue };
        if latitude.abs() > 90.0 || longitude.abs() > 180.0 {
            continue;
        }
        let mut cells = Vec::new();
        let mut rest = chunk;
        while let Some(open) = rest.find("<td") {
            let Some(gt) = rest[open..].find('>') else { break };
            let body = &rest[open + gt + 1..];
            let Some(close) = body.find("</td>") else { break };
            cells.push(clean(&body[..close]));
            rest = &body[close + 5..];
        }
        if cells.len() < 11 {
            continue;
        }
        out.push(LinkInfo {
            callsign: call.trim().to_string(),
            node_id: cells[2].parse().unwrap_or(0),
            latitude,
            longitude,
            grid: cells[4].clone(),
            place: cells[5].clone(),
            frequency_mhz: cells[6].parse().ok(),
            tone_hz: cells[7].parse().ok(),
            power_w: cells[8].parse().ok(),
            haat_m: cells[9].parse().ok(),
            antenna: cells[10].clone(),
        });
    }
    out
}

/// The `offset` values of the other pages, read from the page links.
pub fn offsets(html: &str) -> Vec<u32> {
    let mut found: Vec<u32> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("offset=") {
        let preceded = at > 0 && matches!(rest.as_bytes()[at - 1], b'?' | b'&');
        let digits: String = rest[at + 7..].chars().take_while(char::is_ascii_digit).collect();
        if preceded {
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 && !found.contains(&n) {
                    found.push(n);
                }
            }
        }
        rest = &rest[at + 7..];
    }
    found.sort_unstable();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two rows in the shape echolink.org/links.jsp served on 2026-12-07.
    const HTML: &str = r#"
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
"#;

    #[test]
    fn parses_rows() {
        let links = parse(HTML);
        assert_eq!(links.iter().map(|l| l.callsign.as_str()).collect::<Vec<_>>(), ["G0DEMO-R", "CE3DEMO-L"]);
        let a = &links[0];
        assert_eq!(a.node_id, 100001);
        assert!((a.latitude - 51.6113).abs() < 0.0001);
        assert!((a.longitude - 0.5207).abs() < 0.0001);
        assert_eq!(a.grid, "JO01go");
        assert_eq!(a.place, "Wickford, United Kingdom");
        assert_eq!(a.frequency_mhz, Some(145.238));
        assert_eq!(a.tone_hz, Some(110.9));
        assert_eq!(a.power_w, Some(25));
        assert_eq!(a.haat_m, Some(3));
        assert_eq!(a.antenna, "0dB omni");
        assert_eq!(a.band(), "2 m");
        let b = &links[1];
        assert_eq!(b.latitude, -33.39);
        assert_eq!(b.tone_hz, None);
        assert_eq!(b.power_w, None);
        assert_eq!(b.antenna, "");
        assert_eq!(b.band(), "70 cm");
    }

    #[test]
    fn finds_other_pages() {
        assert_eq!(offsets(HTML), [200, 400]);
    }
}

// MARK: keeping the table on disk, and distances

/// The table as tab-separated text, one station per line, for a local cache file.
pub fn to_tsv(links: &[LinkInfo]) -> String {
    fn tidy(s: &str) -> String {
        s.replace(['\t', '\n', '\r'], " ")
    }
    fn opt<T: ToString>(v: &Option<T>) -> String {
        v.as_ref().map(|x| x.to_string()).unwrap_or_default()
    }
    links
        .iter()
        .map(|l| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                tidy(&l.callsign), l.node_id, l.latitude, l.longitude, tidy(&l.grid), tidy(&l.place),
                opt(&l.frequency_mhz), opt(&l.tone_hz), opt(&l.power_w), opt(&l.haat_m), tidy(&l.antenna)
            )
        })
        .collect()
}

/// Read back what `to_tsv` wrote. Lines that do not fit are skipped.
pub fn from_tsv(text: &str) -> Vec<LinkInfo> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 11 {
                return None;
            }
            Some(LinkInfo {
                callsign: f[0].to_string(),
                node_id: f[1].parse().unwrap_or(0),
                latitude: f[2].parse().ok()?,
                longitude: f[3].parse().ok()?,
                grid: f[4].to_string(),
                place: f[5].to_string(),
                frequency_mhz: f[6].parse().ok(),
                tone_hz: f[7].parse().ok(),
                power_w: f[8].parse().ok(),
                haat_m: f[9].parse().ok(),
                antenna: f[10].to_string(),
            })
        })
        .collect()
}

/// Great-circle distance in metres between two (latitude, longitude) points.
pub fn distance_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let (dlat, dlon) = ((b.0 - a.0).to_radians(), (b.1 - a.1).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().asin()
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn tsv_round_trip_and_distance() {
        let links = vec![
            LinkInfo { callsign: "K7DEMO-R".into(), node_id: 482113, latitude: 46.801, longitude: -116.868, grid: "DN16".into(), place: "Moscow, ID".into(), frequency_mhz: Some(146.82), tone_hz: Some(103.5), power_w: Some(50), haat_m: None, antenna: "6dB\tomni".into() },
            LinkInfo { callsign: "W1DEMO-R".into(), node_id: 123456, latitude: 41.764, longitude: -72.685, grid: String::new(), place: "Hartford, CT".into(), frequency_mhz: None, tone_hz: None, power_w: None, haat_m: Some(300), antenna: String::new() },
        ];
        let back = from_tsv(&to_tsv(&links));
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].antenna, "6dB omni");
        assert_eq!(back[1], links[1]);
        assert_eq!(from_tsv("too\tshort\n").len(), 0);
        let km = distance_m((46.801, -116.868), (41.764, -72.685)) / 1000.0;
        assert!((3400.0..3600.0).contains(&km), "{km}");
    }
}
