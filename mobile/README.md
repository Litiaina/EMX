# MX Origin for Android and iPhone

These are separate installable MX Origin clients with a native server setup screen. Enter your organization’s HTTPS address, connect, and sign in with your MX Origin account. The apps load that server’s current workspace in a native web view, so modules, records, permissions and branding come from the organization’s deployment.

Connect over your organization’s Wi-Fi, VPN or other approved network. MX Origin needs access to the server to load records, save changes and upload files. A private deployment can use a certificate trusted by managed devices. Enter the certificate’s hostname and the port if the server uses one. The first mobile build expects MX Origin at the root of its HTTPS address.

For a local test, open the same HTTPS address in the phone’s browser before signing in to the app. Use the server’s LAN address as shown on the server setup. `localhost` points to the phone itself. Use MX Origin’s HTTPS listener port when the deployment has a separate HTTP redirect port. A certificate warning means the server is reachable and the phone still needs to trust the workspace certificate. Install private certificates obtained from your administrator. [Android certificate trust](https://developer.android.com/privacy-and-security/security-config) · [iPhone certificate trust](https://support.apple.com/en-us/102390)

Choose **Server → Change server** to close a workspace and enter a different address. The apps save the server address on the device. Treat this as a development build while verifying device-specific behavior such as downloads, Office, calls and notifications.

## Android

Requires Android 8 or later. Build with JDK 17, Gradle 8.13, Android SDK platform 36 and Build Tools 35.0.0.

Run from the repository root.

```sh
gradle -p mobile/android assembleDebug lintDebug
adb install -r mobile/android/app/build/outputs/apk/debug/app-debug.apk
```

Open **MX Origin** from the launcher. Use the debug APK for development testing. The platform file picker supports selecting a file for uploads from the workspace.

## iPhone

Requires iOS 17 or later. Open **MXOrigin.xcodeproj** in Xcode and use the **MXOrigin** scheme. To verify a build without a signing identity, select an iPhone simulator or run the mobile verification workflow on GitHub.

```sh
xcodebuild -project mobile/ios/MXOrigin.xcodeproj -scheme MXOrigin \
  -configuration Debug -destination 'generic/platform=iOS Simulator' \
  CODE_SIGNING_ALLOWED=NO build
```

To install on a physical iPhone, choose a signing team and a connected iPhone in Xcode, then choose **Run**. Apple distribution requires the appropriate signing and provisioning. [Install on development devices](https://developer.apple.com/documentation/xcode/distributing-apps-to-your-development-devices)

## Server address checks

The Java and Swift address checks share [the same cases](tests/workspace-addresses.tsv). They cover HTTPS, IP and port handling, and which destinations can open inside the workspace.
