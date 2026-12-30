#!/bin/bash
set -euo pipefail
image=$1
arch=$(dpkg --print-architecture)
case $arch in
    amd64) digest=78ba507ef493dfebdaaf188f4100f3ee573c06c6a992dd50b3c54176f3d80657 ;;
    arm64) digest=817aeb4d8807e95bdd2050426d36a523700dd932feb0c45bc2a464c4324b10b6 ;;
    *) exit 1 ;;
esac
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
package=librptadv-gateway-pcm-dev_0.1.0.alpha7-2_${arch}.deb
release=https://github.com/cpeter1207/rpt-advanced-network-services/releases/download/asl%2Fv0.1.0-alpha7
curl --fail --location --silent --show-error --retry 3 "$release/$package" -o "$stage/sdk.deb"
echo "$digest  $stage/sdk.deb" | sha256sum -c -
dpkg-deb --fsys-tarfile "$stage/sdk.deb" | tar -xC "$stage" ./usr/share/rpt-advanced/sdk/gateway-pcm-sdk
printf 'FROM %s\nCOPY usr/share/rpt-advanced/sdk/ /usr/share/rpt-advanced/sdk/\n' "$image" |
    docker build --file - --tag "$image" "$stage"
