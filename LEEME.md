# LiteTube

Cliente ligero de YouTube para Windows: interfaz nativa en Rust (egui) + mpv para reproducir + yt-dlp para buscar.
Sin navegador, sin Electron: la ventana de búsqueda usa unas decenas de MB y el video lo decodifica mpv con aceleración por hardware.

## Instalar (Windows)
1. Descarga `mpv` (https://mpv.io/installation/) y `yt-dlp.exe` (https://github.com/yt-dlp/yt-dlp/releases).
2. Pon `mpv.exe` y `yt-dlp.exe` en la misma carpeta que `litetube.exe` (o en el PATH).
3. Abre `litetube.exe`.

## Compilar
- Con Rust instalado: `cargo build --release` -> `target/release/litetube.exe`
- Sin instalar nada: sube esta carpeta a un repo de GitHub; la pestaña Actions compila el .exe (workflow incluido) y lo descargas como artefacto.

## Uso
- Escribe y Enter para buscar, clic en un video para reproducirlo en mpv.
- Pegar un enlace de YouTube lo reproduce directo.
- Selector de calidad (por defecto 720p) y modo "Solo audio".
- En mpv: espacio pausa, flechas buscan, `f` pantalla completa, `q` cierra.

## Mantenimiento
Si YouTube cambia algo y falla la búsqueda: `yt-dlp -U`.
