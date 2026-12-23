# Launcraft

Launcher de escritorio en Rust para un modpack de Minecraft 1.21.1 con Fabric Loader 0.20.1.

- Instala una instancia optimizada y la actualiza desde GitHub Releases.
- Login con cuenta oficial de Microsoft/Minecraft o con un usuario sin conexión.
- Se actualiza solo con Velopack (Setup.exe en Windows, AppImage en Linux).

Estado: fases 0, 1 y 2 completas.

- **Fase 0**: workspace, reglas, CI y ventana vacía.
- **Fase 1**: `launcraft-pack-format` valida el manifiesto `pack.json` (schema, secuencia, rutas, digests, tamaños, URLs y firma Minisign Ed25519). La clave pública de producción está embebida en `PACK_PUBLIC_KEY_BASE64`; la clave privada no está en el repositorio.
- **Fase 2**: `launcraft-core` instala Minecraft 1.21.1, Fabric Loader 0.20.1, Java 21 (`java-runtime-delta`) y el cliente, librerías y recursos oficiales. Descarga en paralelo, verifica SHA-1, reanuda archivos cortados, repara archivos dañados, no redescarga nada en la segunda ejecución y comprueba el espacio libre antes de empezar.

## Datos del jugador

- Windows: `%APPDATA%\Launcraft`
- Linux: `~/.local/share/launcraft`
- Cualquier sistema: `LAUNCRAFT_DATA_DIR` lo sobrescribe (tests y desarrollo).

Dentro:

- `instance/`: carpeta del juego que ve el jugador (`mods`, `config`, `saves`, `options.txt`).
- `runtime/`: archivos administrados (`libraries`, `assets`, `versions`, `java`, `logging` e `install.json`).

## Prueba real de instalación

```bash
cargo test -p launcraft-core --test real_install -- --ignored --nocapture
```

Descarga alrededor de 1 GB desde Mojang, Fabric y el CDN de Java, instala en el directorio de datos, comprueba que la segunda pasada no descarga nada y ejecuta `java -version` con el runtime instalado.
