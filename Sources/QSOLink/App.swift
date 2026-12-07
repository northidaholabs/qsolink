import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    var model: AppModel?

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Lets the app take focus when run straight from `swift run`, outside a bundle.
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let model else { return .terminateNow }
        Task { @MainActor in
            // Sign off from the directory, but never hold up quitting for long.
            await withTaskGroup(of: Void.self) { group in
                group.addTask { await model.signOff() }
                group.addTask { try? await Task.sleep(for: .seconds(3)) }
                await group.next()
                group.cancelAll()
            }
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }
}

@main
struct QSOLinkApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @StateObject private var model = AppModel()

    var body: some Scene {
        Window("QSOLink", id: "main") {
            ContentView()
                .environmentObject(model)
                .frame(minWidth: 440, minHeight: 520)
                .onAppear { delegate.model = model }
        }
        .defaultSize(width: 480, height: 680)
    }
}
