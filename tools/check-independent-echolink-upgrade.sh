#!/bin/bash
# Run in a disposable native Debian 13 container with the qualified packages mounted read-only.
set -euo pipefail
arch=$(dpkg --print-architecture)
name=rpt-advanced-echolink-gateway
case "$arch" in
    amd64) digest=fb1ee778dcccba283f448a7f95a6de6cf5b3ab211dd150ab3393c2f00b0de3d0 ;;
    arm64) digest=f77730d822af72713bb0150c5ff0c933654b6a3453cf20c7e1665fae34f4979c ;;
    *) exit 2 ;;
esac
repo=https://cpeter1207.github.io/USBRadioPlus
curl -fsSL --retry 3 "$repo/usbradioplus-archive-keyring.gpg" -o /tmp/archive.gpg
fpr=$(gpg --batch --show-keys --with-colons /tmp/archive.gpg | awk -F: '$1=="pub"{p=1} $1=="fpr" && p{print $10;p=0}')
test "$fpr" = A0D5A79E0F5C45E9E63679950951502BAC795E55
echo "deb [signed-by=/tmp/archive.gpg] $repo trixie main" > /etc/apt/sources.list.d/fixture.list
apt-get update -qq
old=${name}_0.1.0.alpha2-1_${arch}.deb
curl -fsSL --retry 3 "https://github.com/cpeter1207/$name/releases/download/v0.1.0-alpha2/$old" -o "/tmp/$old"
echo "$digest  /tmp/$old" | sha256sum -c -
apt-get install -y --no-install-recommends "/tmp/$old" rpt-advanced-lang-en-us
snapshot() {
    dpkg-query -W -f='${binary:Package} ${Version} ${db:Status-Abbrev}\n' | awk -v n="$name" '$1 != n'
}
snapshot > /tmp/before
deb=(/candidate/"${name}_"*"_${arch}.deb")
test "${#deb[@]}" = 1
version=$(dpkg-deb -f "${deb[0]}" Version)
dpkg --compare-versions "$version" gt "$(dpkg-query -W -f='${Version}' "$name")"
apt-get install -y --no-install-recommends "${deb[0]}"
test "$(dpkg-query -W -f='${Version}' "$name")" = "$version"
snapshot > /tmp/after
diff -u /tmp/before /tmp/after
