# Launcraft

Launcher de escritorio en Rust para un modpack de Minecraft 1.21.1 con Fabric Loader 0.20.1.

- Instala una instancia optimizada y la actualiza desde GitHub Releases.
- Login con cuenta oficial de Microsoft/Minecraft o con un usuario sin conexión.
- Se actualiza solo con Velopack (Setup.exe en Windows, AppImage en Linux).

Estado: fases 0, 1, 2 y 3 completas.

- **Fase 0**: workspace, reglas, CI y ventana vacía.
- **Fase 1**: `launcraft-pack-format` valida el manifiesto `pack.json` (schema, secuencia, rutas, digests, tamaños, URLs y firma Minisign Ed25519). La clave pública de producción está embebida en `PACK_PUBLIC_KEY_BASE64`; la clave privada no está en el repositorio.
- **Fase 2**: `launcraft-core` instala Minecraft 1.21.1, Fabric Loader 0.20.1, Java 21 (`java-runtime-delta`), cliente, librerías y recursos oficiales. Descarga en paralelo, verifica SHA-1, reanuda archivos cortados, repara archivos dañados, no redescarga nada en la segunda ejecución y comprueba el espacio libre antes de empezar.
- **Fase 3**: `launcraft-core` arma la línea de comandos desde los argumentos oficiales de Mojang y de Fabric, elige la RAM automáticamente (2 GB hasta 6 GiB, 3 GB hasta equipos de 16 GB, 4 GB desde 16 GB) o respeta `max_mb` en `settings.toml`, limpia las variables de AppImage en Linux, impide dos partidas a la vez en la misma instancia y reporta cierres con error junto a las rutas del log del juego y del log del launcher.

## Datos del jugador

- Windows: `%APPDATA%\Launcraft`
- Linux: `~/.local/share/launcraft`
- Cualquier sistema: `LAUNCRAFT_DATA_DIR` lo sobrescribe (tests y desarrollo).

Dentro:

- `instance/`: carpeta del juego que ve el jugador (`mods`, `config`, `saves`, `options.txt`, `logs/latest.log`).
- `runtime/`: archivos administrados (`libraries`, `assets`, `versions`, `java`, `natives`, `logging`, `logs/launcher.log` e `install.json`).
- `settings.toml`: configuración opcional. `max_mb` fija la memoria máxima en MiB; sin archivo o sin el campo, se elige sola.

```toml
[memory]
max_mb = 4096
```

## Pruebas reales

```bash
# Instala unos 1 GB desde Mojang, Fabric y el CDN de Java, y comprueba la segunda pasada.
cargo test -p launcraft-core --test real_install -- --ignored --nocapture

# Abre la ventana real y espera al menú principal (requiere la instalación anterior).
cargo test -p launcraft-core --test real_launch -- --ignored --nocapture
```
