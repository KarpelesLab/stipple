# Packaging for the App Store, Google Play and Linux

`cargo stipple` ([`tools/package`](../tools/package)) turns a Stipple app
into what the stores take: a signed `.ipa` for App Store Connect (and a
`.app` for the simulator), and an Android App Bundle (`.aab`) for Google Play
with a universal APK to install for testing. It reads a manifest in the
app's `Cargo.toml`, builds the app with Cargo, draws the icons from one
image, writes the platform files (`Info.plist`, `AndroidManifest.xml`, the
resources), and signs with keys it finds in environment variables. There is
no Xcode project and no Gradle.

It comes with the crate:

```sh
cargo install --locked stipple      # installs cargo-stipple, which Cargo runs as `cargo stipple`
```

and then, in the app's directory:

```sh
cargo stipple check        # read the manifest
cargo stipple android      # .aab + universal APK
cargo stipple ios --simulator
cargo stipple ios          # .app + .ipa
cargo stipple linux        # a staging root (bin, .desktop, D-Bus .service, icons) + tarball
```

The tool is Python scripts (3.11 or later, standard library only;
`STIPPLE_PYTHON` names the interpreter, else `python3`, or `py -3` on
Windows) that the installed binary carries and runs. The published crate
ships them too, so `cargo stipple` runs the copy in the app's own Stipple
(the release in its `Cargo.lock`) whenever there is one: the packaging
always matches the library the app builds against, whichever release is
installed (an app on a release that didn't ship them, 0.0.9 and earlier,
gets the installed tool's, with a warning). The scripts draw the icons with Stipple's
image code and write the Android `classes.dex` through a small helper:
the installed binary itself when it is the app's release, else a scratch
crate built once against the app's own Stipple. Nothing is added to the
app's dependencies. (Within a checkout of the repository,
`tools/package/cargo-stipple` runs as it is.)

The results go to `target/stipple-package/<platform>/` (or `--out DIR`).
Use a TOML integer from 1 to 2100000000 for `build`. Override it with
`--build N` or decimal digits in `STIPPLE_BUILD_NUMBER` in CI.
The default Cargo profile is `release`. Use `--profile dev` for a debug
build or pass the name of a custom profile. `--features` selects Cargo
features and `-v` prints each command. Android requires at least one
supported ABI. Pass `android --abi x86_64` to build for an emulator, or
repeat `--abi` to include several targets.
Stipple's own examples have their manifests in separate files, given with
`--config`: [`examples/androiddemo/package.toml`](../examples/androiddemo/package.toml)
and [`examples/touchdemo/package.toml`](../examples/touchdemo/package.toml).

## The app's crate

One crate serves both platforms: a binary for iOS and a `cdylib` for Android
(see [Android's entry point](platforms/android.md#the-entry-point)).

```toml
[package]
name = "qr-master"
version = "2.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib", "rlib"]   # the Android library (and the code main.rs uses)

[[bin]]
name = "qr-master"                # the iOS executable
path = "src/main.rs"

[dependencies]
stipple = "0.0"

# Debug symbols for crash reports: file and line in the dSYM, at little cost.
[profile.release]
debug = "line-tables-only"
```

`cargo-stipple android` builds the `[lib]` (or `--example NAME`), `ios` the
binary (`--bin NAME` when there are several, or `--example NAME`).

## The manifest

```toml
[package.metadata.stipple]
id = "com.example.qrmaster"        # the bundle id and the Android package
name = "QR Master"                 # the name under the icon
# version = "2.1.0"                # default: the package's version
build = 42                         # versionCode / CFBundleVersion, raised for every upload
icon = "icons/app.svg"             # one square image: SVG, or PNG/JPEG/WebP at 1024x1024
icon-background = "#16181d"        # behind the icon (iOS icons are opaque)
assets = "assets"                  # the files platform::assets() reads
orientations = ["portrait"]        # portrait, portrait-upside-down, landscape(-left/-right), all
languages = ["en", "fr", "ja"]     # the first is the development language
# url-schemes = ["qrmaster"]       # qrmaster://… opens the app (App::on_open_url)
# associated-domains = ["qrmaster.example"]   # its https links too: universal links, App Links

[package.metadata.stipple.localized.fr]
name = "QR Maître"
usage = { camera = "Pour lire les codes QR." }

[package.metadata.stipple.ios]
minimum-os = "15.0"
device-family = ["iphone", "ipad"]
usage = { camera = "To scan QR codes.", photo-library = "To read a code from a picture." }
# uses-encryption = false          # ITSAppUsesNonExemptEncryption (HTTPS alone is exempt)
# entitlements = "ios/app.entitlements"
# privacy-api = { UserDefaults = ["CA92.1"] }   # added to Stipple's own
# info = { UIStatusBarHidden = true }           # any other Info.plist keys
# app-groups = ["group.com.example.qrmaster"]   # shared containers (see App extensions)
# game-center = true               # com.apple.developer.game-center, for platform::game_services

[package.metadata.stipple.android]
permissions = ["CAMERA", "POST_NOTIFICATIONS"]
# min-sdk = 24
# target-sdk = 35                  # Play's current requirement (the default)
# abis = ["arm64-v8a", "armeabi-v7a", "x86_64"]
# lib-name = "qr_master"           # android.app.lib_name: default, the [lib]'s name
# scheduled-notifications = true   # platform::schedule_notification's receiver and dex
# drag-files = true                # the FileProvider files dragged out of the app go through
# network = true                   # ACCESS_NETWORK_STATE, for platform::network and App::on_network
# media-playback = true            # platform::MediaSession's foreground service, playing on in the background
# billing = true                   # the Play Billing Library for platform::store (or a version: "8.3.0")
# play-review = true               # Google Play's In-App Review for platform::request_review (or "2.0.2")
# play-games = true                # Play Games Services v2 for platform::game_services (or "22.1.0")
# play-games-app-id = "123456789012"   # its project id: the APP_ID meta-data (needed with play-games)
# splash-background = "#16181d"    # Android 12's splash screen
# icon-foreground = "icons/fg.svg" # the adaptive icon's layer (default: icon)
# icon-monochrome = "icons/mono.svg"   # Android 13's themed icons
# icon-scale = 0.667               # how much of the 108 dp layer the image covers
# java = "android/java"            # the app's own Java sources (javac + d8), or a list of directories
# dex = ["android/vpn.dex"]        # prebuilt dex files, added as classes<N>.dex
# manifest-fragment = "android/manifest-fragment.xml"   # merged into the manifest (see below)
# libraries = ["android/libs"]     # .aar and .jar files (or directories of them) for that Java
# res = "android/res"              # the app's own resources (an app widget's layout), compiled with aapt2

[package.metadata.stipple.linux]
# prefix = "/usr"                  # where it installs (--prefix overrides)
# dbus-activatable = true          # DBusActivatable=true + a session bus .service file
# categories = ["Utility"]         # the .desktop file's Categories
# comment = "Reads QR codes"
# mime-types = ["image/png"]       # files it opens (url-schemes become x-scheme-handler/…)
# actions = [{ id = "new-window", name = "New Window" }]   # [Desktop Action]s
```

`cargo-stipple check` prints what it understood; unknown keys are errors.

**Permissions.** iOS asks for each one with the sentence in `usage` (short
names: `camera`, `microphone`, `photo-library`, `photo-library-add`,
`location`, `location-always`, `contacts`, `calendars`, `reminders`,
`bluetooth`, `motion`, `face-id`, `speech`, `local-network`, `tracking`,
`health-share`, `health-update`; any `NS…UsageDescription` key as it is). An
app that touches the camera without one is killed. Android's are
`android.permission.` names (`CAMERA` is short for
`android.permission.CAMERA`).

**Languages.** Each `localized.<lang>` gives the name (and the iOS prompts)
in that language: `<lang>.lproj/InfoPlist.strings` on iOS,
`values-<lang>/strings.xml` on Android. With more than one language, iOS
lists `CFBundleLocalizations` and Android 13 a `locales_config`, so both
offer a per-app language in the system settings, which
`platform::preferred_languages()` then reports (see
[localization.md](localization.md)). Language tags are BCP 47 (`pt-BR`,
`zh-Hans`).

**Orientations.** The phone's allowed orientations: `UISupportedInterfaceOrientations`
on iOS and `android:screenOrientation` on Android. An iPad gets every
orientation (iPad multitasking requires it) unless `ios.ipad-orientations`
says otherwise, which makes the app full screen. The app can narrow them
further at run time with `App::orientations`.

## URLs that open the app

`url-schemes` and `associated-domains` claim the URLs `App::on_open_url`
hears (see [os-integration.md](os-integration.md#urls-that-open-the-app)):

- **`url-schemes`**: custom schemes, lowercase (`myapp`, `com.example.app`
  for the reverse-DNS redirect URIs OAuth providers like). iOS gets a
  `CFBundleURLTypes` entry; Android an intent filter (`VIEW`, `DEFAULT`,
  `BROWSABLE`, the schemes) on Stipple's `Link` activity, with the
  `classes.dex` it lives in. Any app can claim any scheme, so a scheme
  proves nothing about who sends the URL: for a sign-in, use PKCE.
- **`associated-domains`** (or its other name, `app-links`): https domains
  whose links open the app, verified by a file the domain serves.
  `example.com`, `*.example.com` (its subdomains), `example.com/auth` (on
  Android, only links under that path; iOS takes the paths from the
  server's file), `example.com?mode=developer` (iOS: fetched from the server
  itself, on a device in developer mode, rather than Apple's CDN). iOS gets
  the `com.apple.developer.associated-domains` entitlement (`applinks:`),
  which the provisioning profile must allow (the app id's Associated Domains
  capability; signing warns when it doesn't); Android an `android:autoVerify`
  https intent filter per domain on the `Link` activity. The domain serves
  `/.well-known/apple-app-site-association` and
  `/.well-known/assetlinks.json`: their contents are in
  [os-integration.md](os-integration.md#urls-that-open-the-app).

```toml
[package.metadata.stipple]
url-schemes = ["myapp"]
associated-domains = ["example.com", "*.example.com"]
```


## Icons

One square image makes every icon. SVG is drawn at each size; a raster
image is scaled down (give it at 1024×1024). Leave the background
transparent and set `icon-background`:

- **iOS**: the image over the background, at 1024×1024, in an asset catalog
  that Xcode's `actool` compiles (`Assets.car`, and the `CFBundleIcons` keys);
  iOS rounds the corners. Without Xcode the tool writes loose PNGs instead,
  which the simulator and ad hoc installs show but App Store Connect
  rejects.
- **Android**: an adaptive icon (Android 8 and later): the background colour
  and the image as the foreground layer, at `icon-scale` of the 108 dp layer
  (two thirds by default: the 72 dp the launcher shows; it then masks a
  circle or a squircle out of it, so keep what matters in the middle), in
  every density; plus the image over the background as the legacy icon.
  Android 12 shows it on the splash screen too.

## iOS

Needs a Mac, with Xcode for the icon catalog and the toolchain keys App
Store Connect checks, and the Rust targets:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

**The simulator.** `cargo-stipple ios --simulator` builds for
`aarch64-apple-ios-sim` and signs ad hoc. As Xcode does for the simulator,
the app's entitlements are linked into its executable (`cargo rustc` with
`-sectcreate __TEXT __entitlements`, and their DER form from macOS's `derq`
in `__TEXT,__ents_der`), where the simulator reads them: an application
identifier and a keychain access group (`<team>.<id>`, the team from
`STIPPLE_IOS_TEAM_ID` or `SIMULATOR`), so the Keychain
([secure-storage.md](secure-storage.md)) works, then the manifest's
entitlements, the `ios.entitlements` file's included. Each extension's
executable is linked with its own the same way. The signatures carry the
app groups and nothing else: a simulator process is a macOS process, and
macOS doesn't start one whose ad hoc signature claims a restricted
entitlement (an application identifier, anything under
`com.apple.developer.`), so what an entitlements file holds for a device
(a Network Extension's, push, iCloud) stays out of them, and the same
manifest builds for both.

```sh
xcrun simctl install booted "target/stipple-package/ios-sim/QR Master.app"
xcrun simctl launch booted com.example.qrmaster
```

**A device and the App Store.** `cargo-stipple ios` builds for
`aarch64-apple-ios`, writes the dSYM next to the `.app`, signs, and zips the
`.ipa` (`Payload/QR Master.app`). It signs with:

| Variable | |
|---|---|
| `STIPPLE_IOS_SIGN_IDENTITY` | the certificate: `"Apple Distribution: Example Inc (TEAMID1234)"` for the App Store, `"Apple Development: …"` for your devices, or its SHA-1 (`security find-identity -v -p codesigning`) |
| `STIPPLE_IOS_PROVISIONING_PROFILE` | the `.mobileprovision` for the app id (App Store profile for the store; development or ad hoc for devices) |
| `STIPPLE_IOS_PROVISIONING_PROFILE_<NAME>` | each [app extension](#app-extensions)'s profile, for its own app id (`_TUNNEL` for `name = "Tunnel"`) |
| `STIPPLE_IOS_KEYCHAIN` | optional: the keychain holding the identity (CI) |

The profile is copied into the bundle as `embedded.mobileprovision`, and its
entitlements (the app id, made specific when the profile's is a wildcard;
the team; `get-task-allow` for development) are signed in, with
`ios.entitlements` on top for push, iCloud, associated domains and the
like. Without an identity the bundle is signed ad hoc: fine for the
simulator, refused by devices and the store, unless Xcode signs it (below).
`game-center = true` adds `com.apple.developer.game-center`, which Game
Center ([game-services.md](game-services.md)) needs: App IDs have the
capability on by default, and the tool warns when the profile doesn't
grant it.

### Signing through Xcode (cloud-managed certificates)

An app that Xcode signed with automatic signing has no distribution
certificate in any keychain: Apple keeps it in the cloud, and Xcode uses it
when it exports a build. `cargo stipple ios` does the same when given the
team and no identity: it signs the bundle ad hoc, wraps it in an
`.xcarchive` (with the dSYM), and runs `xcodebuild -exportArchive
-allowProvisioningUpdates`, which re-signs it with the team's cloud-managed
certificate and makes the provisioning profiles it needs (the app's and each
extension's). The `.ipa` and the signed `.app` land where they always do.

| Variable | |
|---|---|
| `STIPPLE_IOS_TEAM_ID` | the team (`ABCDE12345`, under Membership in the developer account); with no `STIPPLE_IOS_SIGN_IDENTITY`, Xcode signs |
| `STIPPLE_ASC_KEY_ID`, `STIPPLE_ASC_ISSUER_ID` | an [App Store Connect API key](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api) (Admin or App Manager) to sign in with; without them, the account added in Xcode > Settings > Accounts |
| `STIPPLE_ASC_KEY_PATH` | the key's `.p8` (default: `AuthKey_<KEYID>.p8` in `./private_keys`, `~/private_keys`, `~/.private_keys` or `~/.appstoreconnect/private_keys`, where `altool` looks) |
| `STIPPLE_IOS_EXPORT_METHOD` | `app-store-connect` (the default), `release-testing` (ad hoc), `debugging` (development), `enterprise` |
| `STIPPLE_IOS_UPLOAD` | `1`: Xcode uploads the build to App Store Connect instead of writing the `.ipa` |

```sh
STIPPLE_IOS_TEAM_ID=ABCDE12345 STIPPLE_ASC_KEY_ID=KEYID STIPPLE_ASC_ISSUER_ID=ISSUER-UUID \
    cargo stipple ios
```

Xcode makes certificates and profiles but, for a build it didn't archive
itself, doesn't register app ids or change their capabilities: each bundle
id (the app's and its extensions') is registered in the account, with its
app groups, associated domains and the like turned on, as they are for an
app that Xcode built before. The entitlements are the ones the bundle is
signed with ad hoc (the manifest's associated domains, app groups and
`entitlements` file); Xcode adds the team's and the profile's. The build
number stays the manifest's (`manageAppVersionAndBuildNumber` is off). Xcode
is needed (not only its command line tools), and this runs only on a Mac.

What the bundle holds:

- `Info.plist`: the id, the version (`CFBundleShortVersionString`, up to three
  numbers) and build, the display name, `UILaunchScreen` (an empty one: the
  app's background colour until the first frame, and no letterboxing),
  `UIApplicationSceneManifest`, the device families and orientations, the
  usage descriptions, `ITSAppUsesNonExemptEncryption`, the minimum iOS, and
  the `DT…` keys naming the SDK and Xcode (App Store Connect rejects a build
  without them). `plutil -lint` checks it.
- `PrivacyInfo.xcprivacy`, the privacy manifest App Store Connect checks
  for required-reason APIs. Stipple's own are declared: file timestamps
  (`C617.1`, reading the bundle's assets and the app's files) and the system
  boot time (`35F9.1`, the monotonic clock behind animations and timers).
  Add the app's with `ios.privacy-api`, or give a whole file with
  `ios.privacy-manifest`. No tracking and no collected data are declared:
  if the app collects any, say so in a file of your own.
- The icon, the `.lproj` directories, and `assets/`.

### App extensions

Widgets, share extensions, notification service extensions and Network
Extension providers (a VPN's packet tunnel) are app extensions: separate
executables the system starts, each in the app's `PlugIns/<Name>.appex`
with its own `Info.plist`, entitlements and provisioning profile. Each
`[[package.metadata.stipple.ios.extension]]` makes one:

```toml
[package.metadata.stipple.ios]
app-groups = ["group.com.example.vpn"]   # com.apple.security.application-groups

[[package.metadata.stipple.ios.extension]]
name = "Tunnel"                          # PlugIns/Tunnel.appex
bin = "tunnel"                           # the Cargo target (or example = "...")
# bundle-id-suffix = "tunnel"            # the default: the name in lower case
# bundle-id = "com.example.vpn.tunnel"   # or the whole id: the app's, a dot, more
point = "com.apple.networkextension.packet-tunnel"   # NSExtensionPointIdentifier
principal-class = "PacketTunnelProvider" # NSExtensionPrincipalClass
app-groups = true                        # the app's groups (or a list of some of them)
# entitlements = "ios/tunnel.entitlements"   # on top (Network Extensions, keychain groups...)
# attributes = { NSExtensionActivationRule = "TRUEPREDICATE" }   # NSExtensionAttributes
# extension = { NSExtensionMainStoryboard = "MainInterface" }   # other NSExtension keys
# info = { CFBundleDisplayName = "Tunnel" }  # other Info.plist keys
# minimum-os = "15.0"                    # default: the app's
# entry = "main"                         # or "NSExtensionMain"
```

`cargo-stipple ios` builds each target for the app's Rust target and
writes its bundle: the executable; an `Info.plist` with
`CFBundlePackageType` `XPC!`, the `NSExtension` dictionary, and the app's
version and build (App Store Connect refuses an extension whose differ);
the privacy manifest; and, signing for a device, its profile as
`embedded.mobileprovision` (and a `<Name>.appex.dSYM` next to the app's).
Each extension is signed before the app, with entitlements made as the
app's are, for its own id: the profile's, the app groups it opts into, then
its `entitlements` file (for the simulator they are linked into its
executable, and its signature has the app groups alone, as the app's;
see "The simulator" above). The manifest is checked first: names, ids and
profile variables are unique, every id is the app's followed by a dot and
more, and an extension's groups are the app's. A warning says when a
profile doesn't grant a group the bundle asks for.

**The entry point.** An extension's executable runs Foundation's
`NSExtensionMain`, which creates the principal class and serves the host.
With `entry = "main"` (the default) the Rust `main` runs first: it
registers the principal class with the Objective-C runtime
(`objc_allocateClassPair` on the system's superclass,
`NEPacketTunnelProvider` or `UNNotificationServiceExtension`;
`class_addMethod` for each method it overrides; `objc_registerClassPair`),
then calls
[`platform::extension_main()`](os-integration.md#shared-containers-app-groups),
which hands the process to `NSExtensionMain`.
[`examples/extensiondemo/extension.rs`](../examples/extensiondemo/extension.rs)
is a notification service extension written that way, in the
`extensiondemo` app ([its manifest](../examples/extensiondemo/package.toml)).
With `entry = "NSExtensionMain"` the executable is linked with
`-e _NSExtensionMain` (and Foundation), as Xcode links extensions, and the
Rust `main` never runs: for a principal class from elsewhere (a Swift or
Objective-C static library linked into the binary).

**What works inside an extension.** An extension has no `UIApplication`,
and most get tight memory limits (a packet tunnel about 50 MB). Stipple's
non-UI parts work without `App::run`: `platform::dirs()` (the extension's
own container), `app_info()` (the `.appex`'s `Info.plist`),
`platform::shared_dir(group)` (the app group's container, shared with the
app), `preferred_languages()` and `locale()`, and files, threads and timers
of the extension's own. Calls that need the app (`open_url`, message boxes,
file pickers) fail or do nothing there rather than crash. Stipple UI inside
an extension (a share sheet's view, a widget) isn't supported: widgets are
SwiftUI views (WidgetKit), and an extension's view controller isn't wired to
Stipple's renderer.

**Signing for a device.** Each app id (the app's and every extension's) is
registered in the developer account with the app group and its
capabilities, and has its own provisioning profile: set
`STIPPLE_IOS_PROVISIONING_PROFILE_<NAME>` for each extension next to the
app's `STIPPLE_IOS_PROVISIONING_PROFILE`. A Network Extension also needs
`com.apple.developer.networking.networkextension` (`["packet-tunnel-provider"]`)
in an `entitlements` file for both the app and the extension, and runs only
on a device, not in the simulator (where the app and the extension's
executable still launch: the entitlement isn't in their signatures).

**Uploading.** Use Apple's Transporter app (drag the `.ipa` in), or from a
terminal with an [App Store Connect API key](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api):

```sh
xcrun altool --validate-app -f "QR Master-2.1.0.ipa" -t ios \
    --apiKey KEYID --apiIssuer ISSUER-UUID
xcrun altool --upload-app -f "QR Master-2.1.0.ipa" -t ios \
    --apiKey KEYID --apiIssuer ISSUER-UUID
```

(The key file goes in `~/.appstoreconnect/private_keys/AuthKey_KEYID.p8`.)
The build then shows in App Store Connect under TestFlight once processed;
the app's record (name, description, screenshots, privacy answers, age
rating) is filled in there. For crash reports with file and line, upload the
`.dSYM` too (Xcode's Organizer, or your crash reporter's tool); it holds what
the release profile kept (`debug = "line-tables-only"`).

## Android

Needs the Android SDK (`ANDROID_HOME`, with `build-tools` 35 or later for
`aapt2`, `zipalign -P` and `apksigner`, and `platforms;android-35`), an NDK
(`ANDROID_NDK_HOME`, or the newest under `$ANDROID_HOME/ndk`), a JDK
(`keytool`, `jarsigner`), and the Rust targets:

```sh
sdkmanager "platforms;android-35" "build-tools;35.0.0" "ndk;28.2.13676358"
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
```

`cargo-stipple android` builds the cdylib for every ABI with the NDK's clang
(and its `ar` and `cc` for build scripts), linked for 16 KB pages, which
Play requires for 64-bit libraries on Android 15 (the tool checks each
library's ELF segments). It writes the manifest (the `NativeActivity` with
`android.app.lib_name`, the `configChanges` and `NoActionBar` theme Stipple
needs, predictive back, the permissions, for scheduled notifications
the `Alarm` receiver with its `classes.dex`, and with `drag-files` the
`FileProvider` files dragged out of the app go through (the same dex), with
`media-playback` the `MediaPlayback` foreground service a playing media
session runs in, with `FOREGROUND_SERVICE` and
`FOREGROUND_SERVICE_MEDIA_PLAYBACK` (the same dex; see
[media-session.md](media-session.md#android-in-the-background)), and
for `url-schemes` and `associated-domains` the `Link` activity and its intent
filters (the same dex again); see
[android.md](platforms/android.md#packaging)), adds the Play Billing Library
with `billing` (its dex files and manifest entries, from
`tools/android/billing.py`; see [purchases.md](purchases.md)), fetches
Google Play's In-App Review with `play-review` and Play Games Services with
`play-games` (below), compiles and
adds the app's own Java and dex files and merges its manifest fragment
([below](#the-apps-own-java-classes-and-components)), compiles the resources with
`aapt2`, and links them twice:

- **The bundle** (`QR Master-2.1.0.aab`): the module `base/` with the manifest
  and resources in protocol buffer format, `lib/<abi>/`, `assets/`, `dex/`,
  and the bundle's configuration (Play splits by ABI and density but keeps
  every language in the base, so the per-app language works; images,
  sounds and other compressed assets stay uncompressed in the APKs Play
  makes). Signed with `jarsigner`. This is what Play takes.
- **The universal APK** (`QR Master-2.1.0-universal.apk`): every ABI in one,
  libraries stored uncompressed and aligned to 16 KB, signed with
  `apksigner` (v2 and v3). `adb install` it to test what you'll upload.

The bundle is checked with [bundletool](https://github.com/google/bundletool/releases)'s
`bundletool validate`: `BUNDLETOOL=/path/to/bundletool-all.jar` (or an
executable), else `bundletool` on `PATH`, else the tool fetches release
1.18.1's jar from GitHub into `target/stipple-package/` once, checked
against its SHA-256, and runs it with `java` (`BUNDLETOOL=none` skips the
check); `bundletool build-apks
--bundle app.aab --output app.apks --connected-device` then installs exactly
what Play would send to the device in front of you.

### The app's own Java classes and components

Some things Android only does through a Java class the system instantiates
by name from the manifest: a `Service` (a `VpnService`, a foreground service
for playback or sync), a `TileService` (a Quick Settings tile), a
`BroadcastReceiver` (boot completed), an app widget provider, a push
message service. An app ships those itself, next to what Stipple writes:

- **`java`**: a directory of Java sources (or a list of them), in package
  directories (`android/java/com/example/app/Tunnel.java`). The tool
  compiles them with the JDK's `javac` (`$JAVA_HOME/bin/javac`, else the one
  on `PATH`) as Java 8 against the platform's `android.jar`, dexes them with
  the build-tools' `d8` (`--release` for the release profile, `--min-api`
  the app's `min-sdk`), and adds the result as the next `classes<N>.dex`.
  These are the developer's build tools, found at packaging time (a clear
  error says which is missing); nothing is linked into the app. The
  platform's `android.jar` is on the class path, with the `libraries`.
- **`libraries`**: Android libraries for that Java: `.aar` and `.jar` files,
  or directories of them (each `.aar` and `.jar` directly inside). See
  [below](#android-libraries-aars-and-jars).
- **`res`**: a directory of the app's own resources (or a list of them), in
  Android's layout (`res/layout/`, `res/xml/`, `res/values/`,
  `res/drawable/`...), for the components: an app widget's layout and
  provider info, a tile's icon, strings. They're compiled with `aapt2
  compile` and linked over Stipple's own (the app's win where both name the
  same resource), and with `java` or `libraries` `aapt2` also writes the
  `R` class (the app's package's), compiled with the sources, so the Java
  says `R.layout.widget`; the manifest fragment names them as usual
  (`android:resource="@xml/widget_info"`, `android:label="@string/..."`).
- **`dex`**: prebuilt dex files (built some other way, or from a library),
  each added as the next `classes<N>.dex` (the tool checks each is a dex).
- **`manifest-fragment`**: an XML file with a bare `<manifest>` root, whose
  entries are merged into the manifest the tool writes (or into
  `android.manifest`), so the app keeps everything Stipple generates. At
  the top level: `<uses-permission>` (and `-sdk-23`), `<uses-feature>`,
  `<queries>`, `<permission>`, `<permission-group>`, `<permission-tree>`,
  `<supports-screens>`, `<supports-gl-texture>`. In `<application>`: any
  child (`<service>`, `<receiver>`, `<provider>`, `<activity>`,
  `<meta-data>`, `<uses-library>`, ...), and attributes the generated
  `<application>` doesn't set (`android:allowBackup`,
  `android:usesCleartextTraffic`, ...). `${applicationId}` is the package,
  and a component named with a leading `.` is in the app's package (written
  out in full in the manifest), as in Gradle.

The dex files go in this order: Stipple's own (`scheduled-notifications`,
`drag-files`, `media-playback`), the Play Billing Library's (`billing`), the `java` sources'
with the `libraries`' classes, then `dex`; with any of them the manifest says
`android:hasCode="true"`.

```xml
<!-- android/manifest-fragment.xml -->
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <uses-permission android:name="android.permission.FOREGROUND_SERVICE"/>
  <application>
    <service android:name=".Tunnel" android:exported="false"
        android:permission="android.permission.BIND_VPN_SERVICE">
      <intent-filter><action android:name="android.net.VpnService"/></intent-filter>
    </service>
    <receiver android:name=".Boot" android:exported="true">
      <intent-filter><action android:name="android.intent.action.BOOT_COMPLETED"/></intent-filter>
    </receiver>
  </application>
</manifest>
```

**Conflicts are errors, not duplicates.** An entry the manifest already has
is refused with what it clashes with: a permission listed in `permissions`
or added by a Stipple feature (`scheduled-notifications` adds
`RECEIVE_BOOT_COMPLETED`, `billing` adds `com.android.vending.BILLING`), a
component class already declared (`android.app.NativeActivity`, Stipple's
`org.stipple.android.Alarm` receiver, `Files` provider and `Link` activity, the billing
library's activities), a provider authority already taken, a `<meta-data>`
of the same name, or an `<application>` attribute with another value (the
same value is fine). Entries the fragment repeats itself are refused too, as
are `<uses-sdk>` (that's `min-sdk` and `target-sdk`), attributes on the
fragment's `<manifest>`, and Gradle's `tools:` merge instructions.

How the classes reach the app's Rust (`System.loadLibrary` and `native`
methods, `JNI_OnLoad`), and what runs when Android starts the process for
a service with no activity: see
[android.md](platforms/android.md#the-apps-own-java-classes).
[`examples/androidservice`](../examples/androidservice) is a working app
with a `Service`, a `BroadcastReceiver` and an app widget whose layout,
label and provider info are its own resources.

#### Android libraries (AARs and jars)

An app's Java often needs a library: AndroidX, a vendor's SDK. With no
Gradle, `libraries` lists the files themselves (downloaded from Maven, or
built); the tool fetches nothing and resolves no dependencies, so a
library's own dependencies are listed too (its `.pom` names them). What
Gradle would do with them, the tool does with the SDK's tools:

- **A `.jar`** goes on `javac`'s class path for the `java` sources and is
  dexed with them by `d8` (which desugars Java 8 to 11 features for
  `min-sdk`).
- **An `.aar`** (an Android library) is unpacked: its `classes.jar` and
  `libs/*.jar` as above; its `AndroidManifest.xml` merged into the app's
  after the app's own entries and fragment, as Gradle's merger does: what the
  manifest already has wins (a permission, a `<meta-data>`, a provider
  authority are left out when they're there), a component the app declares
  already gets the library's `<meta-data>` it lacks (so several libraries
  can register with androidx.startup's `InitializationProvider`), relative
  class names are in the library's package, `${applicationId}` is the app's,
  and `tools:` attributes, `<uses-sdk>` and the library's `<application>`
  attributes are dropped (with a warning for what an app may miss); its
  `res/` compiled and linked under the app's (the app's `res` win); and an
  `R` class written for its package (`aapt2 link --extra-packages`) and
  compiled with the app's, so the library's `R.string.x` resolves at run
  time; its `assets/` join the app's (the app's win), and its
  `jni/<abi>/*.so` go into `lib/` for the ABIs built.

Kotlin libraries need the Kotlin standard library's jar listed too;
`proguard.txt`, `lint.jar` and annotation processors are ignored (nothing
is shrunk). [`examples/androidservice/package-libraries.sh`](../examples/androidservice/package-libraries.sh)
packages that example with androidx.startup's AAR and its dependencies
(androidx.tracing's AAR, androidx.annotation's jar), fetched and checked
against their SHA-256, and an initializer of the app's that the library's
provider runs at process start.

#### Google Play's In-App Review and Play Games Services

`platform::request_review` and `platform::game_services` drive two of
Google's libraries over JNI, which Stipple can't ship: `play-review = true`
adds In-App Review (`com.google.android.play:review`, 2.0.2), `play-games =
true` Play Games Services v2 (`com.google.android.gms:play-services-games-v2`,
22.1.0), or the version given. The tool resolves each one's dependencies
from Google's Maven repository and Maven Central (compile and runtime
scopes, the highest version asked for winning, as Gradle does; cached in
`~/.cache/stipple/maven`, so the next build is offline) and packages the
AARs and jars as [libraries](#android-libraries-aars-and-jars): their
resources compiled (Play Core's dialog activity and Play Games' activities
name themes of their own), their manifests merged (Google Play services'
version meta-data, Play Games' init provider and `<queries>`), their classes
dexed. That needs a JDK's `javac` for the `R` classes. With either of
them, `billing` joins the same closure instead of `tools/android/billing.py`'s
dex files, so the dependencies they share come once.

Play Games also needs the game's project id (the Play Console, *Play Games
Services → Configuration*): `play-games-app-id = "123456789012"` writes it
as the `com.google.android.gms.games.APP_ID` meta-data, through a string
resource (`@string/stipple_play_games_app_id`: the SDK reads the value as a
string, which a bare number in the manifest isn't). An app with its own
`android.manifest` adds that `<meta-data>` itself; the resource is there.
The Play Console's Play Games credential names the package and the SHA-1 of
the key that signs what users get (Play App Signing's, and the upload key's
for testing); a mismatch fails sign-in with `DEVELOPER_ERROR`. See
[game-services.md](game-services.md).

**Signing.** Play signs what users download with a key it keeps (Play App
Signing); you sign uploads with an upload key:

```sh
keytool -genkeypair -keystore upload.jks -alias upload -keyalg RSA -keysize 2048 -validity 10000
```

| Variable | |
|---|---|
| `STIPPLE_ANDROID_KEYSTORE` | the keystore file |
| `STIPPLE_ANDROID_KEYSTORE_PASSWORD` | its password |
| `STIPPLE_ANDROID_KEY_ALIAS` | the key (optional when the keystore holds only one) |
| `STIPPLE_ANDROID_KEY_PASSWORD` | optional: the key's password, when not the keystore's |

Without them the tool signs with a debug key it makes in
`target/stipple-package/work/`: fine for testing, and Play refuses it. Keep
the upload key safe: losing it means asking Play's support to reset it.

**Uploading.** In the [Play Console](https://play.google.com/console),
create the app, then under Testing (internal testing first) or Production
create a release and upload the `.aab`. Every upload needs a higher `build`
(the `versionCode`). The store listing (descriptions, screenshots, the 512
px icon, the feature graphic), the content rating, the data safety form and
the target audience are filled in there. The Play Developer API
(`edits.bundles.upload`) uploads from CI with a service account.

## Linux

`cargo stipple linux` builds the binary for the host (or `--linux-target`)
and installs it into a staging root, `target/stipple-package/linux/root/`,
under the prefix (`/usr`, or `linux.prefix`, or `--prefix`), with a tarball
of it beside (`<id>-<version>-<arch>.tar.gz`) for a distribution package's
`DESTDIR` or a plain `cp -a`:

| File | What it is |
|---|---|
| `bin/<name>` | the executable |
| `share/<name>/assets/` | files from the manifest's `assets` directory, preserving subdirectories and skipping dotfiles |
| `share/applications/<id>.desktop` | `Name` (and its translations), `Exec=… %U`, `Icon=<id>`, `Categories`, `StartupWMClass=<id>` (with `AppInfo::new(id)`, the X11 class and the Wayland app id), `MimeType` (`x-scheme-handler/` for each of `url-schemes`, then `linux.mime-types`), `Actions` |
| `share/dbus-1/services/<id>.service` | with `dbus-activatable`: `Name=<id>`, `Exec=… --gapplication-service` |
| `share/icons/hicolor/<n>x<n>/apps/<id>.png` | 16 to 512 px, drawn from `icon` (and `scalable/apps/<id>.svg` for an SVG) |

With `linux.dbus-activatable = true` the `.desktop` file says
`DBusActivatable=true`, and desktops call the app's
`org.freedesktop.Application` on the session bus instead of running `Exec`;
the `.service` file lets the bus start it for the call. The app must turn
on `App::dbus_activatable(true)` (with `App::single_instance` under the
same id) to serve it; see [os-integration.md](os-integration.md#one-instance-reopening-and-the-dock).
A desktop action is `ActivateAction(id)` then (`Launch::action`); a desktop
that doesn't activate over D-Bus runs its `Exec`, which only starts or
raises the app.

The binary name determines the asset directory, including for examples.
For a binary named `my-app` under `/usr/bin`, `platform::assets()` reads
`/usr/share/my-app/assets/`. You can move the entire prefix or run the
staged binary directly. An existing `STIPPLE_ASSETS` directory takes
precedence. See [packaged files](os-integration.md) for other platforms.

## In CI

The `package-ios` and `package-android` jobs in
[`.github/workflows/visual.yml`](../.github/workflows/visual.yml) package
`touchdemo` and `androiddemo` on every push: the simulator `.app` is
installed and launched (it reports the name, version and build the tool
wrote), the device `.ipa` is checked (signature, icon catalog, plists, the
`Payload/` layout), `extensiondemo` is packaged with its extension (the
`.appex`'s plist, both signatures and their app-group entitlements, and a
restricted entitlement from their entitlements files: in the device build's
signatures, and for the simulator in the executables only; in the
simulator the app launches and the extension's executable, run in its
bundle, reads what the app wrote in the shared container; required), and the bundle is validated and split by bundletool and
the APK read back by `aapt2`, `apksigner` and `zipalign`. The
`os-integration-linux` job packages `instancedemo` for Linux, validates its
`.desktop` file, installs it, and lets a private session bus start it
through the `.service` file it wrote. To sign for real
in your own CI, decode the keystore or certificate and profile from secrets
into files, and set the variables above. On macOS, import the `.p12` into a
temporary keychain:

```sh
security create-keychain -p "" build.keychain
security import cert.p12 -k build.keychain -P "$P12_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "" build.keychain
security list-keychains -s build.keychain login.keychain
export STIPPLE_IOS_KEYCHAIN=build.keychain
```

Or, with no certificate to import, let Xcode sign: write the App Store
Connect key's `.p8` from a secret into a file, and set
`STIPPLE_IOS_TEAM_ID`, `STIPPLE_ASC_KEY_ID`, `STIPPLE_ASC_ISSUER_ID` and
`STIPPLE_ASC_KEY_PATH` ([above](#signing-through-xcode-cloud-managed-certificates)).

## Not yet

- Play Asset Delivery (asset packs) and iOS on-demand resources: all assets
  go into the base module and the bundle.
- Stipple-drawn UI inside an app extension (see [App extensions](#app-extensions)),
  App Clips and Instant Apps.
- Maven resolution for `android.libraries` (the files are the developer's,
  dependencies included), Gradle's `tools:node`/`tools:replace` merge
  instructions, and shrinking (R8, ProGuard rules).
- Uploading itself: the tool stops at the signed files, except through
  Xcode (`STIPPLE_IOS_UPLOAD`).
- macOS (`.app`/`.pkg` for the Mac App Store, notarization), Windows (MSIX)
  and Linux Flatpak, AppImage, `.deb` and `.rpm` packages (Linux gets a
  staging root and a tarball).
