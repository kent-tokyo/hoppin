# Container image

English | [日本語](README.ja.md)

Build the image from a checkout with Docker:

```sh
docker build -t hoppin:local .
docker run --rm hoppin:local --version
docker run --rm -v "$PWD/data:/data:ro" hoppin:local inspect /data/input.csv
```

The image contains the Hoppin CLI and embedded web UI. Its default command is
`--help`; supply any Hoppin command after the image name. It runs as UID and GID
65532 and uses `/work` as its working directory. Bind-mounted input and output
directories must be accessible to that identity. The image does not include Git
or an operating-system credential store; use environment variables or mounted
credentials for connectors that need them.

To run the web UI on the local machine:

```sh
docker run --rm -p 127.0.0.1:4580:4580 \
  -v "$PWD/work:/work" hoppin:local serve --host 0.0.0.0 --no-keychain
```

Open the URL with `?token=…` that the server prints (`docker logs` shows it
again). Set `-e HOPPIN_SERVE_TOKEN=…` to keep the same token between runs.

The token is the only access control and the connection is plain HTTP.
Publishing to loopback restricts host access, but other containers on the same
network can still reach the port; use an isolated network and do not expose it
to untrusted users. Ensure the
mounted work directory is writable by UID 65532 if run history is enabled;
`--no-history` disables persistent history and schedules.

The container workflow builds the image, checks the non-root CLI, CP932 input,
and embedded UI, and scans the final image for fixed critical vulnerabilities.
Image scanning does not guarantee detection of every vulnerability in statically
linked Rust dependencies. This Dockerfile builds a local image; it does not
publish an image to a registry.
