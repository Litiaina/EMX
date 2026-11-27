import SwiftUI

@main
struct MXOriginApp: App {
    var body: some Scene {
        WindowGroup { WorkspaceRoot() }
    }
}

@MainActor
private struct WorkspaceRoot: View {
    @AppStorage("workspace_address") private var savedAddress = ""
    @State private var input = ""
    @State private var error = ""
    @State private var showChangeServer = false
    @State private var surface = WorkspaceSession()

    private var workspace: WorkspaceAddress? { WorkspaceAddress.parse(savedAddress) }

    var body: some View {
        Group {
            if let workspace {
                VStack(spacing: 0) {
                    HStack {
                        Button {
                            surface.back()
                        } label: {
                            Image(systemName: "chevron.backward")
                        }
                        .accessibilityLabel("Back")
                        .disabled(!surface.canGoBack)

                        Text(workspace.display)
                            .font(.subheadline)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button("Server") { showChangeServer = true }
                    }
                    .padding(.horizontal)
                    .frame(minHeight: 44)
                    Divider()

                    if surface.loading && surface.message.isEmpty {
                        ProgressView("Loading workspace")
                            .progressViewStyle(.linear)
                            .labelsHidden()
                    }
                    if !surface.message.isEmpty {
                        VStack(alignment: .leading, spacing: 10) {
                            Text(surface.message)
                            Button("Retry") { surface.load(workspace) }
                                .buttonStyle(.bordered)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding()
                    }
                    WorkspaceBrowser(session: surface, address: workspace)
                        .id(workspace.home)
                        .accessibilityHidden(!surface.message.isEmpty)
                        .opacity(surface.message.isEmpty ? 1 : 0)
                        .allowsHitTesting(surface.message.isEmpty)
                }
                .confirmationDialog("Change server?", isPresented: $showChangeServer, titleVisibility: .visible) {
                    Button("Change server", role: .destructive) {
                        input = savedAddress
                        savedAddress = ""
                        surface.close()
                        surface = WorkspaceSession()
                    }
                } message: {
                    Text("This closes the current workspace. Save your work before changing servers.")
                }
            } else {
                connectionForm
            }
        }
    }

    private var connectionForm: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Image("ProductMark")
                    .resizable()
                    .scaledToFit()
                    .frame(width: 60, height: 60)
                    .accessibilityHidden(true)
                Text("MX Origin").font(.largeTitle.bold())
                Text("Connect to your organization’s workspace.").foregroundStyle(.secondary)

                Text("HTTPS server address").font(.headline)
                TextField("https://workspace.example.org", text: $input)
                    .accessibilityLabel("HTTPS server address")
                    .keyboardType(.URL)
                    .textContentType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .textFieldStyle(.roundedBorder)
                    .submitLabel(.go)
                    .onSubmit(connect)
                if !error.isEmpty {
                    Text(error).foregroundStyle(.red)
                } else {
                    Text("Use the HTTPS address and port provided by your administrator.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                Button(action: connect) {
                    Text("Connect").frame(maxWidth: .infinity, minHeight: 28)
                }
                .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: 440, alignment: .leading)
            .padding(24)
            .frame(maxWidth: .infinity)
        }
    }

    private func connect() {
        guard let next = WorkspaceAddress.parse(input) else {
            error = "Enter the HTTPS address. If you copied an HTTP link, ask for the HTTPS address and port."
            return
        }
        error = ""
        savedAddress = next.home.absoluteString
    }
}
