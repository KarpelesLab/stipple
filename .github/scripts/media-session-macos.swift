// macOS's Now Playing as another app sees it, through the MediaRemote
// framework (private: what Control Center and the media keys' daemon use),
// for .github/scripts/media-session-macos.sh.
//
//   swiftc -o nowplaying .github/scripts/media-session-macos.swift
//   ./nowplaying info          # the now-playing info, as key=value lines
//   ./nowplaying send toggle   # play, pause, toggle, stop, next, previous
//
// Since macOS 15.4 MediaRemote answers only entitled processes: there the
// info comes back empty (`info: none`), which says nothing about the app.
import Foundation

let bundle = CFBundleCreate(
    kCFAllocatorDefault,
    NSURL(fileURLWithPath: "/System/Library/PrivateFrameworks/MediaRemote.framework"))
guard let bundle else {
    print("no MediaRemote.framework")
    exit(2)
}

typealias GetInfo = @convention(c) (DispatchQueue, @escaping @convention(block) (NSDictionary?) -> Void) -> Void
typealias SendCommand = @convention(c) (Int, NSDictionary?) -> Bool

func function<T>(_ name: String, _ type: T.Type) -> T? {
    guard let p = CFBundleGetFunctionPointerForName(bundle, name as CFString) else { return nil }
    return unsafeBitCast(p, to: type)
}

let args = CommandLine.arguments
switch args.count > 1 ? args[1] : "" {
case "info":
    guard let getInfo = function("MRMediaRemoteGetNowPlayingInfo", GetInfo.self) else {
        print("no MRMediaRemoteGetNowPlayingInfo")
        exit(2)
    }
    getInfo(DispatchQueue.main) { info in
        guard let info, info.count > 0 else {
            print("info: none")
            exit(0)
        }
        for (key, value) in info {
            let name = "\(key)".replacingOccurrences(of: "kMRMediaRemoteNowPlayingInfo", with: "")
            if name == "ArtworkData" {
                print("ArtworkData=\((value as? Data)?.count ?? 0) bytes")
            } else {
                print("\(name)=\(value)")
            }
        }
        exit(0)
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + 5) {
        print("info: no answer")
        exit(1)
    }
    dispatchMain()
case "send":
    let commands = ["play": 0, "pause": 1, "toggle": 2, "stop": 3, "next": 4, "previous": 5]
    guard args.count > 2, let command = commands[args[2]],
        let send = function("MRMediaRemoteSendCommand", SendCommand.self)
    else {
        print("usage: nowplaying send play|pause|toggle|stop|next|previous")
        exit(2)
    }
    print("sent \(args[2]): \(send(command, nil))")
default:
    print("usage: nowplaying info | send COMMAND")
    exit(2)
}
