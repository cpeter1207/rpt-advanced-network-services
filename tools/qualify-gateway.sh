#!/bin/bash
set -euo pipefail
phase=${1:?quality or native}
key=${2:?gateway}
arch=${3:-}
root=$PWD/gateways/$key
cd "$root"
if [[ -n ${CACHED_QUALITY_IMAGE:-} ]]; then
    image=$CACHED_QUALITY_IMAGE
else
    case "$key" in
        asl)
            image=ghcr.io/cpeter1207/rpt-advanced-quality-debian13:latest
            docker pull "$image"
            ;;
        phone|echolink|webrtc)
            image=grouped-$key-quality:local
            docker build --pull -t "$image" -f containers/quality.Dockerfile containers
            bash "$GITHUB_WORKSPACE/tools/stage-pcm-client.sh" "$image"
            ;;
        *) exit 2 ;;
    esac
fi
if [[ $phase == image ]]; then
    echo "image=$image" >> "$GITHUB_OUTPUT"
    exit 0
fi
runner=$GITHUB_WORKSPACE/workflow-tools/tools/run-in-quality-container.sh
export RPTADV_CONTAINER_PULL=0
case "$phase" in
    quality)
        sh "$runner" "$image" "$root" make -j2 quality
        ;;
    native)
        case "$key" in
            echolink|webrtc)
                sh tools/native-platform.sh prepare "$arch" "$image" "$RUNNER_TEMP/$key-cargo"
                sh tools/native-platform.sh verify "$arch" "$image" "$RUNNER_TEMP/$key-cargo"
                ;;
            asl|phone)
                sh "$runner" "$image" "$root" sh -ec '
                    test "$(dpkg --print-architecture)" = "$1"
                    make platform-verify QUALITY_IMAGE="$2"
                ' sh "$arch" "$image"
                if [[ $arch == amd64 ]]; then
                    sh "$runner" "$image" "$root" make coverage
                fi
                ;;
        esac
        ;;
    *) exit 2 ;;
esac
