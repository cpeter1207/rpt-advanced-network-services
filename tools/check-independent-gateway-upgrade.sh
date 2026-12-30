#!/bin/bash
# Run in a disposable native Debian 13 container with the qualified packages mounted read-only.
set -euo pipefail
arch=$(dpkg --print-architecture)
gateway=${1:?gateway}
name=rpt-advanced-$gateway-gateway
case "$gateway/$arch" in
    asl/amd64) previous=5; digest=72ec1bb76072a1342f92ec21fdc40563c334fee62bcef03e496b0625fbb34ff4 ;;
    asl/arm64) previous=5; digest=eb7ef2178c0393dd3e8a11acd5fd7414454078d57628a9c3a45a19abf00cdd1a ;;
    echolink/amd64) previous=2; digest=fb1ee778dcccba283f448a7f95a6de6cf5b3ab211dd150ab3393c2f00b0de3d0 ;;
    echolink/arm64) previous=2; digest=f77730d822af72713bb0150c5ff0c933654b6a3453cf20c7e1665fae34f4979c ;;
    phone/amd64) previous=3; digest=95f1249327f91f05bd66de1855cec50683d28a2d66f5b5cb41e6c8b99ac9d9e7 ;;
    phone/arm64) previous=3; digest=c2d6dc8be671e2e6f921f348a949b9e547e11bc26302be46505c8c2926ca8113 ;;
    webrtc/amd64) previous=4; digest=de1749755aa72f63422f875a0432428c88cb27ff595b9c0a4b4f3872f72bef1f ;;
    webrtc/arm64) previous=4; digest=df97a5683d8ea38f28cd84933713ec7703a8f7f09c2fe8f84f6ef527992a5cd5 ;;
    *) exit 2 ;;
esac
repo=https://cpeter1207.github.io/USBRadioPlus
curl -fsSL --retry 3 "$repo/usbradioplus-archive-keyring.gpg" -o /tmp/archive.gpg
fpr=$(gpg --batch --show-keys --with-colons /tmp/archive.gpg | awk -F: '$1=="pub"{p=1} $1=="fpr" && p{print $10;p=0}')
test "$fpr" = A0D5A79E0F5C45E9E63679950951502BAC795E55
echo "deb [signed-by=/tmp/archive.gpg] $repo trixie main" > /etc/apt/sources.list.d/fixture.list
apt-get update -qq
old=${name}_0.1.0~alpha${previous}-1_${arch}.deb
baseline=https://raw.githubusercontent.com/cpeter1207/USBRadioPlus/59d46c4b38c9a11026503f509689619b64cc6163
curl -fsSL --retry 3 "$baseline/pool/main/r/$name/$old" -o "/tmp/$old"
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
# APT can select newer binaries from the ASL source package together.
# Request the installed SDK versions explicitly to exercise the gateway-only transaction.
keep=()
if [[ $gateway == asl ]]; then
    for companion in librptadv-gateway-pcm1 librptadv-gateway-pcm-dev; do
        if installed=$(dpkg-query -W -f='${db:Status-Status} ${Version}' "$companion" 2>/dev/null) && [[ $installed == installed\ * ]]; then
            keep+=("$companion=${installed#installed }")
        fi
    done
fi
apt-get install -y --no-install-recommends "${deb[0]}" "${keep[@]}"
test "$(dpkg-query -W -f='${Version}' "$name")" = "$version"
snapshot > /tmp/after
diff -u /tmp/before /tmp/after
