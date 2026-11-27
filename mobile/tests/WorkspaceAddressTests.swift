import Foundation

@main
struct WorkspaceAddressTests {
    static func main() throws {
        let workspace = WorkspaceAddress.parse("workspace.example.org")!
        let cases = try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
            .split(separator: "\n")

        for test in cases {
            let fields = test.split(separator: "\t").map(String.init)
            let input = fields[1]
            let parsed = WorkspaceAddress.parse(input)
            let okay: Bool

            switch fields[0] {
            case "connect":
                okay = parsed?.home.absoluteString == fields[2]
            case "reject":
                okay = parsed == nil
            case "same", "other":
                let same = URL(string: input).map(workspace.contains) ?? false
                okay = same == (fields[0] == "same")
            default:
                okay = false
            }
            precondition(okay, String(test))
        }
        print("\(cases.count) workspace address checks passed")
    }
}
