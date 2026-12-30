FROM ghcr.io/cpeter1207/rpt-advanced-quality-debian13@sha256:c3800ed0094d0d01284b70481d3189a76044042b2900594115db2e2a41f2d0fa
COPY fetch-sofia.sh sofia.sha256 usbradioplus-archive.gpg /opt/sip-ci/
RUN bash /opt/sip-ci/fetch-sofia.sh /tmp/sofia-sdk && apt-get install -y --no-install-recommends /tmp/sofia-sdk/*.deb && rm -r /tmp/sofia-sdk
