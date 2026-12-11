# EMX security policy

## Supported release

Security reports are reviewed against the current EMX release candidate,
**1.0.0-rc.1**. Include the exact build you tested, especially if it came from
source. See the [release notes](docs/releases/emx-1.0.0-rc.1.md) for the supported
deployment scope.

## Report a vulnerability privately

Use [GitHub private vulnerability reporting](https://github.com/Litiaina/EMX/security/advisories/new).
If the reporting form is unavailable, open an issue asking for a private
contact and leave the technical details out.

Include the affected version, relevant configuration, expected access or
behavior, observed behavior, and steps to reproduce with synthetic data.
Remove credentials, tokens, personal information, and private deployment
details from logs and screenshots. Share vulnerability details through the
private channel while the maintainer verifies the report and coordinates
disclosure.

Use the [support guide](SUPPORT.md) for ordinary bugs and setup questions.

## Deployment

Install signed release packages and provision the EMX release public key
through a trusted channel. Use deployment-specific TLS credentials and keep
the release signing key on the release machine. See [managed updates](docs/updates.md)
and the [deployment guide](docs/deployment.md).
