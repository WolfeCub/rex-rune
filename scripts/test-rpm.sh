#!/usr/bin/env bash
# CI only. Use a disposable container with no secrets or writable host mounts.
set -euo pipefail
test "${GITHUB_ACTIONS:-}" = true
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
distro=$1
image=$2
reference=$(mktemp -d "$RUNNER_TEMP/rex-rpm-reference.XXXXXXXX")
trap 'rm -rf -- "$reference"' EXIT
dpkg-deb -x "dist/rex-rune_${version}_amd64.deb" "$reference/x86_64"
dpkg-deb -x "dist/rex-rune_${version}_arm64.deb" "$reference/aarch64"
docker run --rm -i -v "$PWD/dist:/packages:ro" -v "$reference:/deb:ro" -w /packages \
    "$image" bash -euo pipefail -s -- "$version" "$distro" <<'BASH'
version=$1
distro=$2
native="./rex-rune-$version-1.x86_64.rpm"
case "$distro" in
    fedora) dnf -y install cpio diffutils rpmlint ;;
    opensuse) zypper --non-interactive install cpio diffutils ;;
    *) exit 2 ;;
esac

for arch in x86_64 aarch64; do
    package="./rex-rune-$version-1.$arch.rpm"
    rpm -qip "$package"
    rpm -qlp "$package"
    rpm -qp --requires "$package"
    test "$(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' "$package")" = "rex-rune $version-1 $arch"
    payload=$(mktemp -d)
    rpm2cpio "$package" | (cd "$payload" && cpio -idm --quiet)
    grep -qx 'channel=rpm' "$payload/usr/share/rex-rune/channel"
    test "$(stat -c '%a' "$payload/usr/share/rex-rune/channel")" = 644
    # Compare every payload file and symlink, except for the intentionally different marker.
    cp "/deb/$arch/usr/share/rex-rune/channel" "$payload/usr/share/rex-rune/channel"
    diff -r --no-dereference "/deb/$arch/usr" "$payload/usr"
    if command -v rpmlint >/dev/null; then
        # Keep the report alongside the payload comparison. Duplicate license texts stay
        # with their respective dependencies, and the release binary stays unchanged.
        rpmlint "$package" || echo "rpmlint reported findings (status $?)"
    fi
done

case "$distro" in
    fedora) dnf -y install "$native" ;;
    opensuse) zypper --non-interactive install --allow-unsigned-rpm "$native" ;;
esac
test "$(rex-rune --version)" = "rex-rune $version"
test "$(rex-linux --version)" = "rex-linux $version"
cmp /usr/bin/rex-rune /deb/x86_64/usr/bin/rex-rune
grep -qx 'channel=rpm' /usr/share/rex-rune/channel
case "$distro" in
    fedora) dnf -y remove rex-rune ;;
    opensuse) zypper --non-interactive remove rex-rune ;;
esac
if rpm -q rex-rune; then
    echo 'rex-rune is still installed' >&2
    exit 1
fi
test ! -e /usr/bin/rex-rune
test ! -L /usr/bin/rex-linux
test ! -e /usr/share/applications/dev.shuv.rex-rune.desktop
test ! -e /usr/share/rex-rune/channel
echo "$distro: install, version, payload and removal passed"
BASH
