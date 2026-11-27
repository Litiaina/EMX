package com.litiaina.mxorigin;

import java.net.URI;
import java.util.Locale;

final class WorkspaceAddress {
    private final URI origin;

    private WorkspaceAddress(URI origin) {
        this.origin = origin;
    }

    static WorkspaceAddress parse(String input) {
        String trimmed = input.trim();
        String candidate = trimmed.contains("://") ? trimmed : "https://" + trimmed;
        URI url = parseHttps(candidate);
        if (url == null || url.getRawQuery() != null || url.getRawFragment() != null
                || !(url.getRawPath().isEmpty() || "/".equals(url.getRawPath()))) {
            return null;
        }
        String host = url.getHost().toLowerCase(Locale.ROOT);
        String port = effectivePort(url) == 443 ? "" : ":" + url.getPort();
        return new WorkspaceAddress(URI.create("https://" + host + port + "/"));
    }

    static URI parseHttps(String value) {
        if (value == null) return null;
        try {
            URI url = URI.create(value);
            if (!"https".equalsIgnoreCase(url.getScheme()) || url.getHost() == null
                    || url.getRawUserInfo() != null || url.getPort() == 0 || url.getPort() > 65535
                    || url.getRawAuthority().endsWith(":")) {
                return null;
            }
            return url;
        } catch (IllegalArgumentException ignored) {
            return null;
        }
    }

    boolean contains(URI url) {
        return url != null
                && origin.getHost().equalsIgnoreCase(url.getHost())
                && effectivePort(origin) == effectivePort(url);
    }

    private static int effectivePort(URI url) {
        return url.getPort() == -1 ? 443 : url.getPort();
    }

    String home() {
        return origin.toString();
    }

    String display() {
        return origin.getRawAuthority();
    }
}
