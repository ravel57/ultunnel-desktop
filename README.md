# Vue 3 + Vite

This template should help get you started developing with Vue 3 in Vite. The template uses Vue 3 `<script setup>` SFCs, check out the [script setup docs](https://v3.vuejs.org/api/sfc-script-setup.html#sfc-script-setup) to learn more.

Learn more about IDE Support for Vue in the [Vue Docs Scaling up Guide](https://vuejs.org/guide/scaling-up/tooling.html#ide-support).

### build for macOS arm64

```
SIGN_IDENTITY="Developer ID Application: Petr Lomakin (ASMHMRKL3K)" \
NOTARY=1 \
NOTARY_PROFILE="notary" \
SCHEME="UltunnelPrivilegedHelper" \
bash src-tauri/macos/bundle/package-macos.sh \
  --target aarch64-apple-darwin
```

### build for macOS x86-64

```
SIGN_IDENTITY="Developer ID Application: Petr Lomakin (ASMHMRKL3K)" \
NOTARY=1 \
NOTARY_PROFILE="notary" \
SCHEME="UltunnelPrivilegedHelper" \
bash src-tauri/macos/bundle/package-macos.sh \
  --target x86_64-apple-darwin
```

### build installer for Windows (NSIS)

```powershell
yarn tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis
```

Установщик (`installMode: "both"`) предлагает два режима установки:
- **С правами администратора (`Program Files`)** — режим VPN (TUN) по умолчанию (`install-defaults.json`: `connection_mode = "tun"`).
- **Без прав администратора (`%LOCALAPPDATA%`)** — режим прокси по умолчанию (`install-defaults.json`: `connection_mode = "proxy"`, `system_proxy = true`). Для обычной учётной записи без прав администратора установщик запускается без запроса UAC и сразу ставит приложение в AppData.

---

version:

[Cargo.toml](src-tauri/Cargo.toml)

[tauri.conf.json](src-tauri/tauri.conf.json)