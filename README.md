# RPT Advanced network services

The ASL, EchoLink, phone and WebRTC gateways have independent source roots under `gateways/`. Each component retains its Debian changelog, package names, Unix sockets, systemd units and native checks. The ASL directory also contains its published gateway PCM SDK and runtime.

The original repositories are the active release publishers during migration. Existing Cargo locks name those repositories and exact commits. New releases from this group require component-scoped quality checks, artifact promotion, and signed APT intake first.
