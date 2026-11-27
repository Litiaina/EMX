package com.litiaina.mxorigin;

import java.nio.file.Files;
import java.nio.file.Path;

final class WorkspaceAddressTests {
    public static void main(String[] args) throws Exception {
        WorkspaceAddress workspace = WorkspaceAddress.parse("workspace.example.org");
        int passed = 0;
        for (String test : Files.readAllLines(Path.of(args[0]))) {
            String[] fields = test.split("\t");
            String input = fields[1];
            WorkspaceAddress parsed = WorkspaceAddress.parse(input);
            boolean okay = switch (fields[0]) {
                case "connect" -> parsed != null && fields[2].equals(parsed.home());
                case "reject" -> parsed == null;
                case "same", "other" -> workspace.contains(WorkspaceAddress.parseHttps(input)) == fields[0].equals("same");
                default -> false;
            };
            if (!okay) throw new AssertionError(test);
            passed++;
        }
        System.out.println(passed + " workspace address checks passed");
    }
}
