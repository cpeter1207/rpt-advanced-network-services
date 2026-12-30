# RPT Advanced network services

The ASL, EchoLink, phone and WebRTC gateways have independent source roots under `gateways/`. Each component retains its Debian changelog, package names, Unix sockets, systemd units and native checks. The ASL directory also contains its published gateway PCM SDK and runtime.

The EchoLink and IAX2 protocol libraries have their own source roots and release tags in the same component inventory. The EchoLink gateway uses `librptadvecholink1`. The AllStarLink gateway uses `librptadv-iax2-client2`. Each provider keeps its public C ABI and Debian runtime and development packages. Use `librptadvecholink/v<VERSION>` or `librptadviax2/v<VERSION>` to promote only the qualified packages for that provider.

The system DNS resolver component uses the tag prefix `rpt-advanced-resolver-adapter/v` and ships `librptadv-system-resolver1`, its debug symbols and development headers.
