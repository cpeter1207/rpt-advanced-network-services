#!/bin/bash
set -euo pipefail
phase=$1
unit=$2
root="gateways/$unit"
if [[ $phase == setup ]]; then
    case "$unit" in
        librptadvecholink)
            image=ghcr.io/cpeter1207/rptadv-echolink-quality-debian13:latest
            docker pull "$image"
            ;;
        librptadviax2|rpt-advanced-resolver-adapter)
            image=grouped-$unit-quality:local
            docker build --pull -t "$image" -f "$root/containers/quality.Dockerfile" "$root/containers"
            ;;
    esac
    printf 'image=%s\ncheckout=%s\n' "$image" "$root" >> "$GITHUB_OUTPUT"
    exit
fi
export RPTADV_CONTAINER_PULL=0 RPTADV_CONTAINER_DOCKER_SOCKET=0
runner=workflow-tools/tools/run-in-quality-container.sh
if [[ $phase == quality ]]; then
    exec bash "$runner" "$CACHED_QUALITY_IMAGE" "$PWD/$root" make -j2 quality
fi
test "$phase" = native
bash "$runner" "$CACHED_QUALITY_IMAGE" "$PWD/$root" bash -ec '
    test "$(dpkg --print-architecture)" = "$1"
    make platform-verify
    if [[ $1 == amd64 ]]; then make coverage; fi
' bash "$3"
mkdir qualified
if [[ $unit == rpt-advanced-resolver-adapter ]]; then
    cp "$root"/build/debian-source/*.deb qualified/
    if [[ $3 == amd64 ]]; then cp "$root"/build/"$unit"-*.tar.gz qualified/; fi
    exit
fi
version=$(dpkg-parsechangelog -l"$root/debian/changelog" -SVersion)
while read -r package; do
    cp "$root/build/${package}_${version}_$3.deb" qualified/
done < <(sed -n 's/^Package: //p' "$root/debian/control")
