# Launcraft

Launcher de escritorio en Rust para un modpack de Minecraft 1.21.1 con Fabric Loader 0.20.1.

- Instala una instancia optimizada y la actualiza desde GitHub Releases.
- Login con cuenta oficial de Microsoft/Minecraft o con un usuario sin conexión.
- Se actualiza solo con Velopack (Setup.exe en Windows, AppImage en Linux).

Estado: fases 0, 1, 2, 3, 4, 5 y 6 completas.

- **Fase 0**: workspace, reglas, CI y ventana vacía.
- **Fase 1**: `launcraft-pack-format` valida el manifiesto `pack.json` (schema, secuencia, rutas, digests, tamaños, URLs y firma Minisign Ed25519). La clave pública de producción está embebida en `PACK_PUBLIC_KEY_BASE64`; la clave privada no está en el repositorio.
- **Fase 2**: `launcraft-core` instala Minecraft 1.21.1, Fabric Loader 0.20.1, Java 21 (`java-runtime-delta`), cliente, librerías y recursos oficiales. Descarga en paralelo, verifica SHA-1, reanuda archivos cortados, repara archivos dañados, no redescarga nada en la segunda ejecución y comprueba el espacio libre antes de empezar.
- **Fase 3**: `launcraft-core` arma la línea de comandos desde los argumentos oficiales de Mojang y de Fabric, elige la RAM automáticamente (2 GB hasta 6 GiB, 3 GB hasta equipos de 16 GB, 4 GB desde 16 GB) o respeta `max_mb` en `settings.toml`, limpia las variables de AppImage en Linux, impide dos partidas a la vez en la misma instancia y reporta cierres con error junto a las rutas del log del juego y del log del launcher.
- **Fase 4**: `launcraft-packctl` (binario `packctl`) gestiona el modpack: importa una instancia de la app de Modrinth, agrega mods de Modrinth con sus dependencias obligatorias, agrega jars locales, quita mods, muestra y aplica actualizaciones, valida `pack.toml`/`pack.lock.json` y publica releases firmadas en GitHub (borrador, subida de assets y recién entonces público).
- **Fase 5**: `launcraft-core` sincroniza el modpack: lee `pack.json` + `pack.json.minisig` de `releases/latest/download`, verifica la firma con la clave de producción, compara con `installed.json`, descarga a `staging/` verificando tamaño y SHA-512, y aplica los cambios con un diario que se deshace solo si hubo un corte. Respeta los archivos del jugador (los mods propios no se tocan; si uno ocupa el nombre de un archivo del pack se mueve a `instance/respaldo/`), avisa si un mod propio repite el id de uno del pack, aplica `enforce`/`once`, repara archivos dañados o faltantes, y si no hay red, la firma es inválida, la secuencia es más vieja o el pack exige un launcher más nuevo, deja intacta la versión instalada y lo informa.
- **Fase 6**: cuentas. Offline: nombre de 3 a 16 letras, números o `_` y UUID estable igual al de Minecraft (`OfflinePlayer:<nombre>`). Microsoft: login en el navegador del sistema con authorization code + PKCE + `state` y redirección a un puerto local temporal en `127.0.0.1`; cadena Microsoft (`consumers`, `XboxLive.signin offline_access`) → Xbox Live → XSTS → Minecraft (entitlements + perfil); solo se guarda el refresh token en el almacén seguro del sistema (si no está disponible, la sesión queda en memoria); mensajes propios para cuenta sin perfil de Xbox, cuenta infantil, región no permitida, sin Minecraft comprado y app no aprobada.

## El modpack

El modpack vive en **https://github.com/aleedt6/launcraft-pack**:

- `pack.toml`: definición editable (nombre, Minecraft, Fabric, `min_launcher`, secuencia, repo y los 62 mods fijados por proyecto y versión).
- `pack.lock.json`: resolución con ids de versión, archivo, URL del CDN de Modrinth, SHA-1, SHA-512 y tamaño.
- Release `v1.0.0` (secuencia 1): `pack.json` firmado y `pack.json.minisig`. Todos los mods se descargan del CDN de Modrinth.

Origen: la instancia "SERVER QUE VOY A ABANDONAR A LA SEMANA" de la app de Modrinth, importada por hash SHA-1 de cada jar con `packctl import-instance`.

### Uso de `packctl`

```bash
cd /home/ripale/Proyectos/launcraft-pack

# Importar una instancia de la app de Modrinth (una sola vez)
packctl import-instance "/ruta/a/profiles/Nombre de la instancia" --repo aleedt6/launcraft-pack

packctl add sodium                   # último release compatible con Fabric + dependencias
packctl add sodium@mc1.21.1-0.8.15-fabric
packctl add ./mi-mod.jar             # jar local: se copia a local/ y se sube en la release
packctl remove sodium
packctl update                       # muestra cambios disponibles
packctl update --apply               # los aplica y agrega dependencias nuevas
packctl check                        # hashes, versiones, duplicados y dependencias (sin red)

# Publicar: requiere GITHUB_TOKEN con permiso repo y la clave privada
GITHUB_TOKEN="$(gh auth token)" packctl publish 1.1.0 --repo aleedt6/launcraft-pack
```

- `--dir <carpeta>` (global) elige el proyecto; por defecto es el directorio actual.
- Clave de firma: `--key <ruta>` o `LAUNCRAFT_PACK_KEY`; por defecto `~/.config/launcraft/keys/pack-signing.key` en Linux y `%APPDATA%\Launcraft\keys\pack-signing.key` en Windows. **Hacé copia de respaldo de esa clave privada.**
- `publish <version>` valida, arma `pack.json`, lo firma, crea la release en borrador, sube `pack.json`, `pack.json.minisig` y los jars locales, la hace pública y recién entonces incrementa `sequence` en `pack.toml`. Si algo falla, borra el borrador.

## Cuentas

En Linux, compilar el llavero (Secret Service) necesita la librería de desarrollo de D-Bus: `libdbus-1-dev` en Debian/Ubuntu, `dbus` en Arch/CachyOS.

- **Sin conexión**: `Session::offline("Nombre")` valida el nombre y calcula el UUID con `OfflinePlayer:<nombre>`. Sirve para jugar en local; los servidores en modo online lo rechazan.
- **Microsoft**: requiere una app registrada en Microsoft Entra (cuentas personales, cliente público, redirección `http://localhost`) con acceso aprobado a la API de Minecraft (`https://aka.ms/mce-reviewappid`). El ID de aplicación se pasa con `LAUNCRAFT_MICROSOFT_CLIENT_ID` en la prueba real; la integración en la interfaz se hace en la Fase 7.
- El `refresh_token` de Microsoft se guarda en el llavero del sistema (Credential Manager en Windows, Secret Service en Linux) bajo el servicio `Launcraft`. Nunca se guardan access tokens en disco ni se escriben tokens en los logs o mensajes de error.

## Datos del jugador

- Windows: `%APPDATA%\Launcraft`
- Linux: `~/.local/share/launcraft`
- Cualquier sistema: `LAUNCRAFT_DATA_DIR` lo sobrescribe (tests y desarrollo).

Dentro:

- `instance/`: carpeta del juego que ve el jugador (`mods`, `config`, `saves`, `options.txt`, `logs/latest.log`).
- `runtime/`: archivos administrados (`libraries`, `assets`, `versions`, `java`, `natives`, `logging`, `logs/launcher.log` e `install.json`).
- `instance/respaldo/`: copias de archivos del jugador que ocupaban el nombre de un archivo del modpack.
- `installed.json`: archivos que instaló el launcher (`enforce`/`once`), secuencia y versión aplicadas. `sync-journal.json`, `staging/` y `rollback/` son transitorios de una actualización.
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

# Descarga el último pack.json publicado y lo verifica con la clave de producción.
cargo test -p launcraft-packctl --test real_published -- --ignored --nocapture

# Sincroniza en un directorio temporal los 62 mods publicados y verifica cada SHA-512.
cargo test -p launcraft-core --test real_sync -- --ignored --nocapture

# Sincroniza el modpack en el directorio de datos real y abre Minecraft con él hasta el menú.
cargo test -p launcraft-core --test real_modpack_launch -- --ignored --nocapture

# Login real con Microsoft (abre el navegador; requiere client ID aprobado).
LAUNCRAFT_MICROSOFT_CLIENT_ID=<app-id> cargo test -p launcraft-core --test real_auth -- --ignored --nocapture
```
