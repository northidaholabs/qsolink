import Charts
import EchoLinkKit
import MapKit
import SwiftUI

// MARK: Map pane: the map, with a summary of whatever is in view underneath

struct MapPane: View {
    @EnvironmentObject var model: AppModel
    @State private var region: MKCoordinateRegion?
    @AppStorage("showMapStats") private var showStats = true

    private var inView: [AppModel.MappedStation] {
        guard let r = region else { return model.mappedStations }
        let latRange = (r.center.latitude - r.span.latitudeDelta / 2)...(r.center.latitude + r.span.latitudeDelta / 2)
        let west = r.center.longitude - r.span.longitudeDelta / 2
        let east = r.center.longitude + r.span.longitudeDelta / 2
        return model.mappedStations.filter { m in
            guard latRange.contains(m.link.latitude) else { return false }
            if r.span.longitudeDelta >= 360 { return true }
            let lon = m.link.longitude
            // The view can straddle the date line.
            return (west...east).contains(lon) || (west...east).contains(lon + 360) || (west...east).contains(lon - 360)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            StationMap(items: model.mappedStations, selection: $model.selection, home: model.home) { region = $0 }
                .overlay(alignment: .top) { banner }
                .overlay(alignment: .bottomTrailing) {
                    Button {
                        withAnimation { showStats.toggle() }
                    } label: {
                        Label(showStats ? "Hide Summary" : "Summary", systemImage: "chart.bar.xaxis")
                    }
                    .controlSize(.small)
                    .padding(8)
                }
            if showStats {
                Divider()
                MapSummary(stations: inView, home: model.home, selection: $model.selection)
            }
        }
        .onAppear { model.prepareMap() }
    }

    @ViewBuilder private var banner: some View {
        let text: String? = {
            if model.loadingLinks && model.links.isEmpty { return "Loading station locations…" }
            if model.filter == .conferences || model.filter == .users {
                return "Only links and repeaters publish a location."
            }
            if model.mappedStations.isEmpty && !model.links.isEmpty { return "No located stations match." }
            return nil
        }()
        if let text {
            Text(text)
                .font(.callout)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(.regularMaterial, in: Capsule())
                .padding(8)
        }
    }
}

// MARK: Summary of the stations in view

struct MapSummary: View {
    let stations: [AppModel.MappedStation]
    let home: CLLocationCoordinate2D?
    @Binding var selection: Station.ID?

    private struct BandCount: Identifiable {
        let band: String
        let count: Int
        var id: String { band }
    }

    private var bands: [BandCount] {
        let counts = Dictionary(grouping: stations, by: { $0.link.band }).mapValues(\.count)
        return LinkInfo.bandOrder.compactMap { b in counts[b].map { BandCount(band: b, count: $0) } }
    }

    private var nearest: [(station: AppModel.MappedStation, meters: CLLocationDistance)] {
        guard let home else { return [] }
        let here = CLLocation(latitude: home.latitude, longitude: home.longitude)
        return stations
            .map { ($0, here.distance(from: CLLocation(latitude: $0.link.latitude, longitude: $0.link.longitude))) }
            .sorted { $0.1 < $1.1 }
            .prefix(4)
            .map { (station: $0.0, meters: $0.1) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 0) {
                figure(stations.count, "in view")
                figure(stations.filter { $0.station.kind == .repeater }.count, "repeaters")
                figure(stations.filter { $0.station.kind == .link }.count, "links")
                figure(stations.filter { $0.station.status == .busy }.count, "busy now", tint: .orange)
            }

            if !stations.isEmpty {
                HStack(alignment: .top, spacing: 16) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("By band").font(.caption).foregroundStyle(.secondary)
                        Chart(bands) { b in
                            BarMark(x: .value("Stations", b.count), y: .value("Band", b.band))
                                .foregroundStyle(Color.accentColor)
                                .cornerRadius(3)
                                .annotation(position: .trailing) {
                                    Text("\(b.count)").font(.caption2).foregroundStyle(.secondary)
                                }
                        }
                        .chartXAxis(.hidden)
                        .chartYAxis {
                            AxisMarks { _ in AxisValueLabel().font(.caption) }
                        }
                        .frame(height: CGFloat(max(bands.count, 1)) * 20)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    if !nearest.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("Nearest to you").font(.caption).foregroundStyle(.secondary)
                            ForEach(nearest, id: \.station.id) { item in
                                Button {
                                    selection = item.station.id
                                } label: {
                                    HStack(spacing: 6) {
                                        Text(item.station.station.callsign).font(.callout.weight(.medium))
                                        Spacer(minLength: 4)
                                        Text(detail(item.station.link, item.meters))
                                            .font(.caption.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                    }
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background)
    }

    private func figure(_ value: Int, _ label: String, tint: Color = .primary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("\(value)").font(.title2.weight(.semibold).monospacedDigit()).foregroundStyle(value == 0 ? .secondary : tint)
            Text(label).font(.caption).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func detail(_ link: LinkInfo, _ meters: CLLocationDistance) -> String {
        let distance = MKDistanceFormatter().string(fromDistance: meters)
        guard let f = link.frequencyMHz else { return distance }
        return String(format: "%.3f · %@", f, distance)
    }
}

// MARK: MapKit view with clustering

final class StationAnnotation: NSObject, MKAnnotation {
    let item: AppModel.MappedStation
    let coordinate: CLLocationCoordinate2D
    let title: String?
    let subtitle: String?

    init(_ item: AppModel.MappedStation) {
        self.item = item
        coordinate = item.coordinate
        title = item.station.callsign
        var parts: [String] = []
        if let f = item.link.frequencyMHz { parts.append(String(format: "%.3f MHz", f)) }
        if let t = item.link.toneHz { parts.append(String(format: "tone %.1f", t)) }
        if !item.link.place.isEmpty { parts.append(item.link.place) }
        subtitle = parts.joined(separator: " · ")
    }
}

final class HomeAnnotation: NSObject, MKAnnotation {
    let coordinate: CLLocationCoordinate2D
    let title: String? = "You"
    init(_ coordinate: CLLocationCoordinate2D) { self.coordinate = coordinate }
}

struct StationMap: NSViewRepresentable {
    let items: [AppModel.MappedStation]
    @Binding var selection: Station.ID?
    let home: CLLocationCoordinate2D?
    let onRegion: (MKCoordinateRegion) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> MKMapView {
        let map = MKMapView()
        map.delegate = context.coordinator
        map.showsZoomControls = true
        map.showsCompass = false
        map.pointOfInterestFilter = .excludingAll
        map.register(MKMarkerAnnotationView.self, forAnnotationViewWithReuseIdentifier: "station")
        map.register(MKMarkerAnnotationView.self, forAnnotationViewWithReuseIdentifier: "home")
        return map
    }

    func updateNSView(_ map: MKMapView, context: Context) {
        let c = context.coordinator
        c.parent = self

        // Stations: replace only when the set, or anything shown about it, changed.
        if c.shown != items {
            c.shown = items
            map.removeAnnotations(map.annotations.filter { $0 is StationAnnotation })
            map.addAnnotations(items.map(StationAnnotation.init))
        }

        // Home marker, and the first view: about 50 miles around home, or the whole world.
        if c.home?.latitude != home?.latitude || c.home?.longitude != home?.longitude {
            c.home = home
            map.removeAnnotations(map.annotations.filter { $0 is HomeAnnotation })
            if let home {
                map.addAnnotation(HomeAnnotation(home))
                if !c.centered {
                    c.centered = true
                    map.setRegion(MKCoordinateRegion(center: home, latitudinalMeters: 160_000, longitudinalMeters: 160_000),
                                  animated: false)
                }
            }
        }

        // Keep the map's selection in step with the list's.
        let selected = map.selectedAnnotations.compactMap { ($0 as? StationAnnotation)?.item.id }.first
        if selected != selection {
            if let target = map.annotations.first(where: { ($0 as? StationAnnotation)?.item.id == selection }) {
                c.programmatic = true
                if !map.visibleMapRect.contains(MKMapPoint(target.coordinate)) {
                    map.setCenter(target.coordinate, animated: true)
                }
                map.selectAnnotation(target, animated: true)
                c.programmatic = false
            } else if selection == nil, let current = map.selectedAnnotations.first {
                map.deselectAnnotation(current, animated: false)
            }
        }
    }

    final class Coordinator: NSObject, MKMapViewDelegate {
        var parent: StationMap
        var shown: [AppModel.MappedStation] = []
        var home: CLLocationCoordinate2D?
        var centered = false
        var programmatic = false

        init(_ parent: StationMap) { self.parent = parent }

        func mapView(_ mapView: MKMapView, viewFor annotation: MKAnnotation) -> MKAnnotationView? {
            if let station = annotation as? StationAnnotation {
                let view = mapView.dequeueReusableAnnotationView(withIdentifier: "station", for: annotation) as! MKMarkerAnnotationView
                view.clusteringIdentifier = "stations"
                view.canShowCallout = true
                view.glyphImage = NSImage(systemSymbolName: "antenna.radiowaves.left.and.right", accessibilityDescription: nil)
                if station.item.station.status == .busy {
                    view.markerTintColor = .systemOrange
                } else {
                    view.markerTintColor = station.item.station.kind == .repeater ? .systemBlue : .systemTeal
                }
                view.displayPriority = .required   // clustering thins them out; the home pin must not hide them
                return view
            }
            if annotation is HomeAnnotation {
                let view = mapView.dequeueReusableAnnotationView(withIdentifier: "home", for: annotation) as! MKMarkerAnnotationView
                view.clusteringIdentifier = nil
                view.markerTintColor = .systemPurple
                view.glyphImage = NSImage(systemSymbolName: "house.fill", accessibilityDescription: nil)
                view.displayPriority = .required
                return view
            }
            if annotation is MKClusterAnnotation {
                let view = MKMarkerAnnotationView(annotation: annotation, reuseIdentifier: nil)
                view.markerTintColor = .systemGray
                view.displayPriority = .required
                return view
            }
            return nil
        }

        func mapView(_ mapView: MKMapView, didSelect view: MKAnnotationView) {
            guard let annotation = view.annotation else { return }
            if let station = annotation as? StationAnnotation {
                if !programmatic { parent.selection = station.item.id }
            } else if let cluster = annotation as? MKClusterAnnotation {
                // Open the cluster up.
                mapView.showAnnotations(cluster.memberAnnotations, animated: true)
                mapView.deselectAnnotation(cluster, animated: false)
            }
        }

        func mapView(_ mapView: MKMapView, regionDidChangeAnimated animated: Bool) {
            let region = mapView.region
            DispatchQueue.main.async { self.parent.onRegion(region) }
        }
    }
}
