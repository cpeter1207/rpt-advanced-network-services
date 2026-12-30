#!/bin/bash
set -euo pipefail
phase=$1
unit=$2
case "$unit" in
    librptadvecholink|librptadviax2|rpt-advanced-resolver-adapter|rpt-advanced-jitter-adapter|rptadv-sip-adapter) exec bash tools/check-provider.sh "$@" ;;
esac
if [[ $phase == setup ]]; then
    bash tools/qualify-gateway.sh image "$unit"
    echo "checkout=gateways/$unit" >> "$GITHUB_OUTPUT"
    exit
fi
bash tools/qualify-gateway.sh "$phase" "$unit" "$3"
if [[ $phase == native ]]; then
    mkdir qualified
    cp "gateways/$unit"/build/debian-source/*.deb qualified/
    docker run --rm -v "$PWD/qualified:/candidate:ro" \
        -v "$PWD/tools/check-independent-gateway-upgrade.sh:/upgrade.sh:ro" \
        ghcr.io/cpeter1207/rpt-advanced-quality-debian13:latest bash /upgrade.sh "$unit"
fi
