#!/bin/bash
# Run in a disposable native Debian 13 container with the qualified packages mounted read-only.
set -euo pipefail
arch=$(dpkg --print-architecture)
gateway=${1:?gateway}
name=rpt-advanced-$gateway-gateway
case "$gateway/$arch" in
    asl/amd64) previous=6; digest=8335e38855ca341176d27623481660e14aae5ef6f7f5c96e73cba325b3d468b0 ;;
    asl/arm64) previous=6; digest=42c32af847cfd41c35244ecaf21c42eb54c1f8f90bcb48b798d4d8c0766f5964 ;;
    echolink/amd64) previous=2; digest=fb1ee778dcccba283f448a7f95a6de6cf5b3ab211dd150ab3393c2f00b0de3d0 ;;
    echolink/arm64) previous=2; digest=f77730d822af72713bb0150c5ff0c933654b6a3453cf20c7e1665fae34f4979c ;;
    phone/amd64) previous=2; digest=3b9dc3f4a1820c5f85dc6a7f3a8e990d695b8759612b5b560e87024ff540051c ;;
    phone/arm64) previous=2; digest=82b18c96f244def66e9a4191ff23c18a693f2a51e2eaad6be172c5868688895e ;;
    webrtc/amd64) previous=3; digest=d6782e0f19a3819877734d7c46b3c8813b3211b5df9dfa78d3b4231c57e4a25d ;;
    webrtc/arm64) previous=3; digest=fc73c6465271b26c3dcfc3756a4b057f40f3a8c87b8ef6e9ec735d2a325744d5 ;;
    *) exit 2 ;;
esac
repo=https://cpeter1207.github.io/USBRadioPlus
curl -fsSL --retry 3 "$repo/usbradioplus-archive-keyring.gpg" -o /tmp/archive.gpg
fpr=$(gpg --batch --show-keys --with-colons /tmp/archive.gpg | awk -F: '$1=="pub"{p=1} $1=="fpr" && p{print $10;p=0}')
test "$fpr" = A0D5A79E0F5C45E9E63679950951502BAC795E55
echo "deb [signed-by=/tmp/archive.gpg] $repo trixie main" > /etc/apt/sources.list.d/fixture.list
apt-get update -qq
old=${name}_0.1.0.alpha${previous}-1_${arch}.deb
curl -fsSL --retry 3 "https://github.com/cpeter1207/$name/releases/download/v0.1.0-alpha$previous/$old" -o "/tmp/$old"
echo "$digest  /tmp/$old" | sha256sum -c -
siblings=()
for peer in asl echolink phone webrtc; do
    if [[ $peer != "$gateway" ]]; then siblings+=("rpt-advanced-$peer-gateway"); fi
done
apt-get install -y --no-install-recommends "/tmp/$old" rpt-advanced-lang-en-us "${siblings[@]}"
test "$(dpkg-query -W -f='${Version}' "$name")" = "0.1.0~alpha$previous-1"
deb=(/candidate/"${name}_"*"_${arch}.deb")
test "${#deb[@]}" = 1
# Prepare the compatible dependency floor separately from the measured upgrade.
apt-get satisfy -y --no-install-recommends "$(dpkg-deb -f "${deb[0]}" Depends)"
test "$(dpkg-query -W -f='${Version}' "$name")" = "0.1.0~alpha$previous-1"
for peer in "${siblings[@]}"; do
    test "$(dpkg-query -W -f='${db:Status-Status}' "$peer")" = installed
done
snapshot() {
    dpkg-query -W -f='${binary:Package} ${Version} ${db:Status-Abbrev}\n' | awk -v n="$name" '$1 != n'
}
snapshot > /tmp/before
version=$(dpkg-deb -f "${deb[0]}" Version)
dpkg --compare-versions "$version" gt "$(dpkg-query -W -f='${Version}' "$name")"
apt-get install -y --no-install-recommends "${deb[0]}"
test "$(dpkg-query -W -f='${Version}' "$name")" = "$version"
snapshot > /tmp/after
diff -u /tmp/before /tmp/after
