import Observation
import SwiftUI
import UIKit
import WebKit

@MainActor
@Observable
final class WorkspaceSession {
    var loading = true
    var message = ""
    var canGoBack = false
    @ObservationIgnored weak var webView: WKWebView?

    func load(_ address: WorkspaceAddress) {
        message = ""
        loading = true
        webView?.load(URLRequest(url: address.home))
    }

    func back() {
        webView?.goBack()
    }

    func close() {
        webView?.stopLoading()
        webView?.navigationDelegate = nil
        webView?.uiDelegate = nil
        webView = nil
    }
}

@MainActor
struct WorkspaceBrowser: UIViewRepresentable {
    let session: WorkspaceSession
    let address: WorkspaceAddress

    func makeCoordinator() -> Navigation { Navigation(session: session, address: address) }

    func makeUIView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.allowsInlineMediaPlayback = true
        configuration.defaultWebpagePreferences.allowsContentJavaScript = true
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = true
        session.webView = view
        view.load(URLRequest(url: address.home))
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {}

    static func dismantleUIView(_ view: WKWebView, coordinator: Navigation) {
        view.stopLoading()
        view.navigationDelegate = nil
        view.uiDelegate = nil
    }

    @MainActor
    final class Navigation: NSObject, WKNavigationDelegate, WKUIDelegate {
        let session: WorkspaceSession
        let address: WorkspaceAddress

        init(session: WorkspaceSession, address: WorkspaceAddress) {
            self.session = session
            self.address = address
        }

        func webView(
            _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            guard let url = action.request.url else {
                decisionHandler(.cancel)
                return
            }
            if action.targetFrame?.isMainFrame == false {
                let allowed = url.scheme == "blob" || url.scheme == "about"
                    || WorkspaceAddress.httpsComponents(url.absoluteString) != nil
                decisionHandler(allowed ? .allow : .cancel)
                return
            }

            if address.contains(url) {
                if action.targetFrame == nil {
                    webView.load(action.request)
                    decisionHandler(.cancel)
                } else {
                    decisionHandler(.allow)
                }
            } else {
                decisionHandler(.cancel)
                if action.navigationType == .linkActivated,
                   WorkspaceAddress.httpsComponents(url.absoluteString) != nil {
                    UIApplication.shared.open(url)
                }
            }
        }

        func webView(
            _ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
            decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
        ) {
            guard response.isForMainFrame,
                  let http = response.response as? HTTPURLResponse else {
                decisionHandler(.allow)
                return
            }

            if let url = http.url, !address.contains(url) {
                failure("The workspace redirected to a different server. Check the workspace address.")
                decisionHandler(.cancel)
            } else if http.statusCode >= 400 {
                failure("The server returned HTTP \(http.statusCode) for the workspace.")
                decisionHandler(.cancel)
            } else {
                decisionHandler(.allow)
            }
        }

        func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
            session.loading = true
            session.canGoBack = webView.canGoBack
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            session.loading = false
            session.message = ""
            session.canGoBack = webView.canGoBack
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            handle(error)
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            handle(error)
        }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            failure("The workspace window stopped. Retry to reconnect.")
        }

        private func handle(_ error: Error) {
            let nsError = error as NSError
            guard nsError.domain != NSURLErrorDomain || nsError.code != NSURLErrorCancelled else {
                return
            }
            let tlsErrors = [
                NSURLErrorSecureConnectionFailed, NSURLErrorServerCertificateHasBadDate,
                NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasUnknownRoot,
                NSURLErrorServerCertificateNotYetValid,
            ]
            if nsError.domain == NSURLErrorDomain && tlsErrors.contains(nsError.code) {
                failure("Couldn’t verify the server’s HTTPS certificate. Check the address and use a certificate trusted by this iPhone.")
            } else {
                failure("Couldn’t reach the workspace. Check its address and your network, then retry.")
            }
        }

        private func failure(_ message: String) {
            session.loading = false
            session.message = message
        }
    }
}
