# Launcraft: reglas para agentes

Launcraft es un launcher de escritorio en Rust para un modpack de Minecraft 1.21.1 con Fabric. El plan completo se ejecuta por fases; cada fase termina cuando pasan todos sus criterios de aceptación.

## Estructura

- `crates/pack-format`: manifiesto `pack.json`, validación y firma. Sin dependencias del resto.
- `crates/core`: cuentas, descargas, instalación, sincronización y arranque. No depende de la interfaz.
- `crates/launcher`: interfaz `iced` y actualización propia (Velopack). Binario `launcraft`.
- `crates/packctl`: herramienta de línea de comandos para publicar el modpack. Binario `packctl`.

## Comandos

La definición de terminado de cada fase es esta secuencia, sin atajos:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npx aislop@0.25.1 ci
cargo deny check
```

## Reglas

- No bajar umbrales de `.aislop/config.yml` (`failBelow: 85`) ni silenciar reglas, lints o tests para pasar.
- Prohibido `unwrap()` y `expect()` fuera de tests, errores ignorados, `TODO`, código muerto y comentarios que repiten lo que dice el código.
- Los errores de librería usan `thiserror`; en binarios se acepta `anyhow`. Nada de `panic!` en producción.
- Los secretos y tokens nunca se registran en logs, ni siquiera cuando una petición falla.
- Los datos del usuario viven en `%APPDATA%\\Launcraft` (Windows) y `~/.local/share/launcraft` (Linux), nunca en la carpeta de instalación que reemplaza Velopack.
- La interfaz sigue la skill `unslop`: negro puro, espaciado en múltiplos de 4, sin degradados, brillos, emojis ni animaciones en bucle.
- Cargar las skills `unslop` (interfaz), `rust-best-practices`, `rust-testing` y `security-and-hardening` antes de tocar su área.
- Consultar la documentación de la versión exacta de cada dependencia antes de usarla.
