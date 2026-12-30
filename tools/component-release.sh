#!/bin/bash
set -euo pipefail
tag=$GITHUB_REF_NAME
[[ $tag =~ ^(asl|echolink|phone|webrtc|librptadvecholink|librptadviax2|rpt-advanced-resolver-adapter|rpt-advanced-jitter-adapter|rptadv-sip-adapter)/v([0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.]+)?)$ ]]
gateway=${BASH_REMATCH[1]}
version=$(dpkg-parsechangelog -l"gateways/$gateway/debian/changelog" -SVersion)
upstream=${version%-*}
test "${upstream/\~/-}" = "${tag#*/v}"
name=rpt-advanced-$gateway-gateway
case "$gateway" in
  librptadvecholink|librptadviax2|rpt-advanced-resolver-adapter|rpt-advanced-jitter-adapter|rptadv-sip-adapter) name=$gateway ;;
esac
mkdir release
for arch in amd64 arm64; do
  packages=("$name" "$name-dbgsym")
  if [[ $gateway == librptadvecholink || $gateway == librptadviax2 || $gateway == rptadv-sip-adapter ]]; then
    mapfile -t packages < <(sed -n 's/^Package: //p' "gateways/$gateway/debian/control")
    test "${#packages[@]}" = 2
  elif [[ $gateway == rpt-advanced-resolver-adapter ]]; then
    packages=(librptadv-system-resolver1 librptadv-system-resolver1-dbgsym librptadv-system-resolver-dev)
  elif [[ $gateway == rpt-advanced-jitter-adapter ]]; then
    packages=(librptadv-system-jitter1 librptadv-system-jitter1-dbgsym librptadv-system-jitter-dev)
  elif [[ $gateway == asl ]]; then
    packages+=(librptadv-gateway-pcm1 librptadv-gateway-pcm1-dbgsym librptadv-gateway-pcm-dev)
  elif [[ $gateway == echolink ]]; then
    packages+=(librptadv-echo-ipc-dev)
  fi
  for package in "${packages[@]}"; do
    deb="$arch/${package}_${version}_${arch}.deb"
    test "$(dpkg-deb -f "$deb" Package)" = "$package"
    test "$(dpkg-deb -f "$deb" Version)" = "$version"
    test "$(dpkg-deb -f "$deb" Architecture)" = "$arch"
    cp "$deb" "release/${package}_${version//\~/.}_${arch}.deb"
  done
done
if [[ $gateway == rptadv-sip-adapter ]]; then
  cp "amd64/$gateway-debian-source.tar.gz" release/
  exit
fi
if [[ $gateway == rpt-advanced-resolver-adapter || $gateway == rpt-advanced-jitter-adapter ]]; then
  cp "amd64/$gateway-$version.tar.gz" release/
  exit
fi
git archive --format=tar.gz --prefix="$name/" -o "release/$name-${version//\~/.}.tar.gz" "HEAD:gateways/$gateway"
