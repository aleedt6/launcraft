# Launcraft

Launcher de escritorio en Rust para un modpack de Minecraft 1.21.1 con Fabric Loader 0.20.1.

- Instala una instancia optimizada y la actualiza desde GitHub Releases.
- Login con cuenta oficial de Microsoft/Minecraft o con un usuario sin conexión (habilitado tras verificar propiedad una vez).
- Se actualiza solo con Velopack (Setup.exe en Windows, AppImage en Linux). Pendiente: Fases 8 y 9.

Estado: fases 0 a 7 implementadas. El login de Microsoft está **aprobado por Mojang** (solicitud "AppID Review" enviada el 23/12/2026; login real verificado el 29/12/2026).

## Fases

- **Fase 0**: workspace, reglas, CI y ventana vacía.
- **Fase 1**: `launcraft-pack-format` valida el manifiesto `pack.json` (schema, secuencia, rutas, digests, tamaños, URLs y firma Minisign Ed25519). La clave pública de producción está embebida en `PACK_PUBLIC_KEY_BASE64`; la clave privada no está en el repositorio.
- **Fase 2**: `launcraft-core` instala Minecraft 1.21.1, Fabric Loader 0.20.1, Java 21 (`java-runtime-delta`), cliente, librerías y recursos oficiales. Descarga en paralelo, verifica SHA-1, reanuda archivos cortados, repara archivos dañados, no redescarga nada en la segunda ejecución y comprueba el espacio libre antes de empezar.
- **Fase 3**: `launcraft-core` arma la línea de comandos desde los argumentos oficiales de Mojang y de Fabric, elige la RAM automáticamente (2 GB hasta 6 GiB, 3 GB hasta equipos de 16 GB, 4 GB desde 16 GB) o respeta `max_mb` en `settings.toml`, limpia las variables de AppImage en Linux, impide dos partidas a la vez en la misma instancia y reporta cierres con error junto a las rutas del log del juego y del log del launcher.
- **Fase 4**: `launcraft-packctl` (binario `packctl`) gestiona el modpack: importa una instancia de la app de Modrinth, agrega mods de Modrinth con sus dependencias obligatorias, agrega jars locales, quita mods, muestra y aplica actualizaciones, valida `pack.toml`/`pack.lock.json` y publica releases firmadas en GitHub (borrador, subida de assets y recién entonces público).
- **Fase 5**: `launcraft-core` sincroniza el modpack: lee `pack.json` + `pack.json.minisig` de `releases/latest/download`, verifica la firma con la clave de producción, compara con `installed.json`, descarga a `staging/` verificando tamaño y SHA-512, y aplica los cambios con un diario que se deshace solo si hubo un corte. Respeta los archivos del jugador (los mods propios no se tocan; si uno ocupa el nombre de un archivo del pack se mueve a `instance/respaldo/`), avisa si un mod propio repite el id de uno del pack, aplica `enforce`/`once`, repara archivos dañados o faltantes, y si no hay red, la firma es inválida, la secuencia es más vieja o el pack exige un launcher más nuevo, deja intacta la versión instalada y lo informa.
- **Fase 6**: cuentas. Offline: nombre de 3 a 16 letras, números o `_` y UUID estable igual al de Minecraft (`OfflinePlayer:<nombre>`). Microsoft: login en el navegador del sistema con authorization code + PKCE + `state` y redirección a un puerto local temporal en `127.0.0.1`; cadena Microsoft (`consumers`, `XboxLive.signin offline_access`) → Xbox Live → XSTS → Minecraft (entitlements + perfil); solo se guarda el refresh token en el almacén seguro del sistema (si no está disponible, la sesión queda en memoria); mensajes propios para cuenta sin perfil de Xbox, cuenta infantil, región no permitida, sin Minecraft comprado y app no aprobada.
- **Fase 7**: interfaz `iced` 0.14 en Rust puro. Ventana 960×640 con barra de título propia (marca de cubo voxel, arrastrar, minimizar, maximizar/restaurar y cerrar) y un paisaje voxel al atardecer dibujado por canvas y cacheado (sol cuadrado, cordilleras escalonadas, abetos y viñeta; sin imágenes externas ni animaciones en bucle). Botón central **JUGAR** de tamaño fijo que integra el progreso: JUGAR → Descargando X % (relleno de acento + tira de 34 bloques) → Actualizando modpack → Iniciando → En juego (superficie serena con "Minecraft está en ejecución") → Reintentar con la causa debajo. Se puede cancelar descarga/sincronización/login. Sin cuenta, JUGAR abre el panel **Cuenta** con "Entrar con Microsoft", nombre sin conexión y "Volver". "Abrir carpeta" abre la instancia en el explorador; Enter activa la acción principal; el pie muestra la cuenta actual, la versión del launcher y el acceso a la carpeta. El modo sin conexión se habilita **solo después** de un login Microsoft con verificación de propiedad exitoso (estilo launcher oficial).

### Interfaz y sistema de diseño

- Tokens en `crates/launcher/src/styles.rs`: paleta (fondo `#0B0C0D`, superficies `#131516`/`#1B1E20`, texto `#F2F3F3`/`#A0A5AA`, un único acento verde musgo `#83CE72`), radios, tipografías y estilos de widgets.
- Tipografías embebidas en `crates/launcher/assets/fonts/` (Geist y Geist Mono, licencia OFL en `OFL.txt`): no se descarga nada en tiempo de ejecución.
- Movimiento en `crates/launcher/src/motion.rs`: duraciones (press 90 ms, hover 140 ms, estados 280 ms, entrada 440 ms) y curvas `cubic-bezier(0.22, 1, 0.36, 1)` y `cubic-bezier(0.4, 0, 0.2, 1)`. Las animaciones son interrumpibles, se suscriben a frames solo mientras hay una transición activa y se desactivan con `reduce_motion = true` en `prefs.toml` o `LAUNCRAFT_REDUCE_MOTION=1` (quedan solo fundidos).
- Escena (`scene.rs`), iconos y controles de ventana (`icons.rs`) y superficie del botón principal (`primary.rs`) se dibujan con `canvas`; el resto son widgets `iced` (texto real y accesible para los tests de interacción).
- Capturas de cada estado en `crates/launcher/tests/snapshots/`; las del diseño anterior quedan como referencia en `tests/snapshots/antes/`.

## El modpack

El modpack vive en **https://github.com/aleedt6/launcraft-pack**:

- `pack.toml`: definición editable (nombre, Minecraft, Fabric, `min_launcher`, secuencia, repo y los 62 mods fijados por proyecto y versión).
- `pack.lock.json`: resolución con ids de versión, archivo, URL del CDN de Modrinth, SHA-1, SHA-512 y tamaño.
- Release `v1.0.0` (secuencia 1): `pack.json` firmado y `pack.json.minisig`. Todos los mods se descargan del CDN de Modrinth.

Origen: la instancia "SERVER QUE VOY A ABANDONAR A LA SEMANA" de la app de Modrinth, importada por hash SHA-1 de cada jar con `packctl import-instance`.

### En Modrinth (puente para jugar con login premium)

- Proyecto: **https://modrinth.com/modpack/launcraft-pack** ("Launcraft Pack"), enviado a revisión de moderadores el 23/12/2026 (estado Under review).
- Versión 1.0.0: `Launcraft-Pack-1.0.0.mrpack` (62 mods, Minecraft 1.21.1, Fabric Loader 0.20.1), generada desde `pack.lock.json` y guardada en `dist/` del repo del pack.
- Licencia MIT para la configuración del pack; los mods se descargan desde Modrinth con sus licencias originales. Categorías: Adventure, Multiplayer, Optimization. Enlaces: source e issues a `aleedt6/launcraft-pack`.
- Tras la aprobación de Modrinth, tu amiga puede instalarlo desde Modrinth App con su login premium (Microsoft aprobado por la app de Modrinth) y actualizarlo desde ahí; el launcher propio Launcraft ya tiene el login de Microsoft aprobado por Mojang.

### Uso de `packctl`

```bash
cd /home/ripale/Proyectos/launcraft-pack

packctl import-instance "/ruta/a/profiles/Nombre de la instancia" --repo aleedt6/launcraft-pack
packctl import-mrpack "/ruta/EEEEEEEEEE 1.0.0.mrpack"   # reemplaza el pack por una exportación de Modrinth
packctl import-mrpack "/ruta/EEEEEEEEEE 1.0.0.mrpack" --publish 1.1.0   # importa y publica en un solo paso
packctl add sodium                   # último release compatible con Fabric + dependencias
packctl add sodium@mc1.21.1-0.8.15-fabric
packctl add ./mi-mod.jar             # jar local: se copia a local/ y se sube en la release
packctl remove sodium
packctl update                       # muestra cambios disponibles
packctl update --apply               # los aplica y agrega dependencias nuevas
packctl check                        # hashes, versiones, duplicados y dependencias (sin red)

GITHUB_TOKEN="$(gh auth token)" packctl publish 1.1.0 --repo aleedt6/launcraft-pack
packctl keygen --force              # nueva clave de firma (minisign Ed25519); imprime la clave pública para PACK_PUBLIC_KEY_BASE64
```

- `import-mrpack <archivo.mrpack>` lee `modrinth.index.json` y `overrides/mods/` de una exportación de la app de Modrinth: los jars de Modrinth quedan como `source = "modrinth"`, los que no están en Modrinth se copian a `local/` (`source = "local"`, se suben como assets de la release) y los resource packs/shader packs indexados quedan fijados por URL (`source = "url"`). Los overrides de configuración no se importan (se informa cuántos se ignoraron). En el repo `launcraft-pack`, `publicar.ps1` / `publicar.sh` hacen importar, publicar, commit y push en un solo comando.
- `--dir <carpeta>` (global) elige el proyecto; por defecto es el directorio actual.
- Clave de firma: `--key <ruta>` o `LAUNCRAFT_PACK_KEY`; por defecto `~/.config/launcraft/keys/pack-signing.key` en Linux y `%APPDATA%\Launcraft\keys\pack-signing.key` en Windows. **Hacé copia de respaldo de esa clave privada.**

## Datos del jugador

- Windows: `%APPDATA%\Launcraft`
- Linux: `~/.local/share/launcraft`
- Cualquier sistema: `LAUNCRAFT_DATA_DIR` lo sobrescribe (tests y desarrollo).

Dentro:

- `instance/`: carpeta del juego que ve el jugador (`mods`, `config`, `saves`, `options.txt`, `logs/latest.log`).
- `instance/respaldo/`: copias de archivos del jugador que ocupaban el nombre de un archivo del modpack.
- `runtime/`: archivos administrados (`libraries`, `assets`, `versions`, `java`, `natives`, `logging`, `logs/launcher.log`, `install.json`).
- `installed.json`: archivos que instaló el launcher (`enforce`/`once`), secuencia y versión aplicadas. `sync-journal.json`, `staging/` y `rollback/` son transitorios de una actualización.
- `settings.toml`: `[memory] max_mb = 4096` opcional.
- `prefs.toml`: preferencias de la interfaz: `offline_username`, `last_account`, `microsoft_client_id`, `offline_unlocked`, `reduce_motion`.

## Login de Microsoft

La app está registrada en Microsoft Entra ID (tenant por defecto `datl03ehotmail.onmicrosoft.com`):

- **Application (client) ID:** `8175411a-d088-4e86-812b-7654097b88ad` (embebido en el launcher; se puede sobrescribir con `microsoft_client_id` en `prefs.toml` o `LAUNCRAFT_MICROSOFT_CLIENT_ID`).
- **Directory (tenant) ID:** `ff475366-9f56-4213-a838-6b07a5b333a0`.
- Cuentas admitidas: todos los usuarios de Microsoft (Entra + personales). Cliente público sin secreto, redirect `http://localhost` (loopback, puerto dinámico), PKCE S256, public client flows habilitado.
- **Solicitud a Mojang:** enviada el 23/12/2026 mediante "AppID Review" (`https://aka.ms/mce-reviewappid`) y **aprobada**: el 29/12/2026 el login real completó Microsoft → Xbox Live → XSTS → Minecraft, entitlements y perfil (`signed in as ripale`). Si la API llegara a responder `Invalid app registration`, el launcher muestra "Microsoft todavía no aprobó esta aplicación para la API de Minecraft (aka.ms/mce-reviewappid)".
- El modo sin conexión queda bloqueado hasta el primer login Microsoft exitoso (que valida entitlements y perfil). Después se puede jugar offline en local; no sirve para servidores online.

## Pruebas

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Capturas de todos los estados de la interfaz (se escriben en crates/launcher/tests/snapshots/)
cargo test -p launcraft-launcher -- --ignored writes_state_snapshots

# Instala unos 1 GB desde Mojang, Fabric y el CDN de Java, y comprueba la segunda pasada.
cargo test -p launcraft-core --test real_install -- --ignored --nocapture

# Abre la ventana real y espera al menú principal (requiere la instalación anterior).
cargo test -p launcraft-core --test real_launch -- --ignored --nocapture

# Sincroniza en un directorio temporal los 62 mods publicados y verifica cada SHA-512.
cargo test -p launcraft-core --test real_sync -- --ignored --nocapture

# Sincroniza el modpack en el directorio de datos real y abre Minecraft con él hasta el menú.
cargo test -p launcraft-core --test real_modpack_launch -- --ignored --nocapture

# Verifica el último pack.json publicado con la clave de producción.
cargo test -p launcraft-packctl --test real_published -- --ignored --nocapture

# Login real con Microsoft (abre el navegador) hasta el perfil de Minecraft.
LAUNCRAFT_MICROSOFT_CLIENT_ID=8175411a-d088-4e86-812b-7654097b88ad cargo test -p launcraft-core --test real_auth -- --ignored --nocapture
```

El launcher tiene 20 tests: render/interacción con `iced_test` (estados de JUGAR, panel de cuenta, gate offline, errores, cancelar, pie de cuenta), animaciones (curvas, interrupciones, movimiento reducido) y el worker. En Linux el llavero necesita `libdbus-1-dev` para compilar.
