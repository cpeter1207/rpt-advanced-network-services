#!/bin/bash
set -euo pipefail
phase=$1
unit=$2
root="gateways/$unit"
if [[ $unit == rptadv-sip-adapter ]]; then
    if [[ $phase == setup ]]; then
        bash tools/stage-component.sh "$unit" production
        docker build --pull -t grouped-sip-quality:local -f "$root/containers/quality.Dockerfile" "$root/ci"
        printf 'image=grouped-sip-quality:local\ncheckout=production\n' >> "$GITHUB_OUTPUT"
        exit
    fi
    export RPTADV_CONTAINER_PULL=0 RPTADV_CONTAINER_DOCKER_SOCKET=0
    bash workflow-tools/tools/run-in-quality-container.sh "$CACHED_QUALITY_IMAGE" "$PWD/production" bash -ec '
        git config --global --add safe.directory /workspace
        if [[ $1 == quality ]]; then
            make lint
            for helper in ci/*.sh; do bash -n "$helper"; done
            python3 -m py_compile ci/*.py
            python3 ci/test_promote_pr.py
            exit
        fi
        test "$(dpkg --print-architecture)" = "$2"
        export DEB_BUILD_OPTIONS=parallel=2
        if [[ $2 == amd64 ]]; then
            make static-analysis docs
            bash ci/coverage.sh
            export DEB_BUILD_OPTIONS="parallel=2 nocheck"
        fi
        bash ci/package.sh
    ' bash "$phase" "$3"
    if [[ $phase == native ]]; then
        mkdir qualified
        cp production/build/packages/*.deb qualified/
        if [[ $3 == amd64 ]]; then
            (cd production/build/packages && tar czf "../../../qualified/$unit-debian-source.tar.gz" -- *.dsc *.orig.tar.gz *.debian.tar.xz)
        fi
    fi
    exit
fi
if [[ $phase == setup ]]; then
    case "$unit" in
        librptadvecholink)
            image=ghcr.io/cpeter1207/rptadv-echolink-quality-debian13:latest
            docker pull "$image"
            ;;
        librptadviax2|rpt-advanced-resolver-adapter|rpt-advanced-jitter-adapter)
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
if [[ $unit == rpt-advanced-resolver-adapter || $unit == rpt-advanced-jitter-adapter ]]; then
    cp "$root"/build/debian-source/*.deb qualified/
    if [[ $3 == amd64 ]]; then cp "$root"/build/"$unit"-*.tar.gz qualified/; fi
    exit
fi
version=$(dpkg-parsechangelog -l"$root/debian/changelog" -SVersion)
while read -r package; do
    cp "$root/build/${package}_${version}_$3.deb" qualified/
done < <(sed -n 's/^Package: //p' "$root/debian/control")
