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

---

### build installer for Windows (NSIS)

```powershell
yarn tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis
```

Установщик (`installMode: "both"`) предлагает два режима установки:
- **С правами администратора (`Program Files`)** — режим VPN (TUN) по умолчанию (`install-defaults.json`: `connection_mode = "tun"`).
- **Без прав администратора (`%LOCALAPPDATA%`)** — режим прокси по умолчанию (`install-defaults.json`: `connection_mode = "proxy"`, `system_proxy = true`). Для обычной учётной записи без прав администратора установщик запускается без запроса UAC и сразу ставит приложение в AppData.

---

### build for Linux AppImage

```bash
sudo bash src-tauri/linux/bundle/package-linux.sh \
    --target x86_64-unknown-linux-gnu \
    --sing-box /home/petr/dev/GolandProjects/sing-box
```

---

version:

[Cargo.toml](src-tauri/Cargo.toml)

[tauri.conf.json](src-tauri/tauri.conf.json)