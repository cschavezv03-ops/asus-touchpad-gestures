# ASUS Touchpad Gestures

Gestos de los bordes de un touchpad ASUS para GNOME en Wayland. El diseño apunta
al ASUS M3607HA con touchpad I²C `ASCP1201:00 093A:3017 Touchpad`, de 149 × 97 mm,
multitáctil de tipo B con cinco slots. El entorno objetivo es Fedora 45 con GNOME 51.

| Gesto | Acción |
| --- | --- |
| Deslizar hacia arriba o abajo por el borde izquierdo | Subir o bajar el volumen |
| Deslizar hacia arriba o abajo por el borde derecho | Subir o bajar el brillo |
| Deslizar hacia la derecha o izquierda por el borde superior | Avanzar o retroceder en el reproductor |
| Deslizar hacia abajo y a la izquierda desde la esquina superior derecha | Abrir los ajustes rápidos de GNOME (Super+S) |
| Dar un toque breve con cuatro dedos | Abrir las notificaciones de GNOME (Super+V) |

El deslizamiento debe comenzar dentro de la franja del borde. La activación
consume los primeros 6 mm por defecto. A partir de ahí, cada paso requiere 5 mm
para volumen o brillo y 12 mm para reproducción. Desde la esquina superior
derecha, una trayectoria claramente axial puede activar brillo o reproducción
si el dedo empezó en la franja correspondiente.

## Compilación y prueba en seco

Requiere Rust y Cargo (`sudo dnf install cargo`). La primera compilación
descarga las dependencias fijadas en `Cargo.lock`:

```bash
cargo build --release --locked
cargo test --locked
./target/release/asus-touchpad-gestures --config packaging/config.toml --check-config
```

Para probar en una sesión de GNOME, usa una cuenta que tenga permiso de lectura
sobre el touchpad. Con los permisos de Fedora por defecto, una ejecución manual
puede necesitar privilegios. Si el servicio está instalado y activo, detenlo
antes de esta prueba para que solo se ejecute una instancia.

```bash
sudo ./target/release/asus-touchpad-gestures --list-devices
sudo ./target/release/asus-touchpad-gestures --config packaging/config.toml --dry-run
```

`--dry-run` imprime los nombres de las acciones sin abrir `/dev/uinput`.
Termina con Ctrl+C. `--check-config` valida el TOML sin abrir dispositivos.

## Instalación

Ejecuta `./install.sh` como usuario normal. El script compila y usa
`sudo` para instalar el binario en `/usr/local/bin`, instalar la unidad y
habilitar e iniciar el servicio. Crea `/etc/asus-touchpad-gestures.toml` si
falta. Si el arranque falla, muestra las últimas entradas del journal e intenta
detener y deshabilitar la unidad.

## Configuración

Por defecto se usa `/etc/asus-touchpad-gestures.toml` si existe. Usa
`--config RUTA` para elegir otro archivo. El paquete incluye un
[ejemplo comentado](packaging/config.toml) con los valores por defecto.

- `device_name` selecciona por coincidencia parcial sin distinguir mayúsculas.
  Sin este campo, el filtro busca `Touchpad` y prefiere los nombres ASUS, ASUE,
  ASUP, ASCP, ASCE, ASCF y ELAN.
- `edge_mm`, `top_mm` y `corner_mm` definen las zonas iniciales. Las franjas
  laterales se limitan a 8 mm y al 8 % del ancho. La superior se limita al
  5 % del alto. La esquina queda dentro de la unión de esas franjas.
- `activation_mm` define la distancia de activación. `max_steps_per_frame`
  limita las acciones emitidas por informe del dispositivo.
- Cada gesto tiene `enabled`. Las tablas `[volume]`, `[brightness]` y
  `[seek]` también aceptan `step_mm` e `invert`.
- `[notifications].tap_ms` mide desde el primer contacto hasta que se levanta
  el último. El valor por defecto es 250 ms. Usa `tap_ms = 200` para una
  ventana más estricta.

Los campos desconocidos y los valores inválidos provocan un error. Tras editar
la configuración del servicio, valídala con
`/usr/local/bin/asus-touchpad-gestures --check-config` y reinicia la unidad con
`sudo systemctl restart asus-touchpad-gestures.service`.

## Desinstalación

Ejecuta `./uninstall.sh` para detener y deshabilitar el servicio y retirar el
binario y la unidad. Agrega `--purge` para borrar también la configuración.

## Seguridad y limitaciones

- El touchpad se abre en solo lectura sin captura exclusiva. La selección
  consulta sysfs antes de abrir el nodo y excluye dispositivos virtuales.
  El proceso no registra coordenadas.
- El servicio corre como root sin capabilities, con sistema de archivos de
  solo lectura, red aislada y acceso a dispositivos limitado. El teclado
  virtual declara solo las teclas de los gestos. Se espera que `/dev/uinput`
  esté disponible en el sistema.
- GNOME gestiona los gestos de tres dedos y los deslizamientos de cuatro dedos.
  El avance y retroceso requieren un reproductor MPRIS que implemente `Seek`
  y que GNOME le reenvíe esas teclas.
- La supresión del movimiento del puntero en los bordes depende del rechazo
  de palma de libinput. El software observa los mismos eventos que GNOME.
- Validación en el M3607HA: GNOME 51 responde a las teclas virtuales de volumen
  y brillo. El motor de gestos solo se ha probado con datos sintéticos. Quedan
  por comprobar los gestos físicos, el avance/retroceso, los paneles de GNOME,
  la suspensión y reanudación, y el servicio instalado.
- Los atajos Super+S y Super+V suponen los valores por defecto de GNOME y una
  distribución de teclado donde S y V están en su posición QWERTY.

## Fuentes

- [FAQ de ASUS sobre Smart Gesture](https://www.asus.com/support/FAQ/1041464/)
- [Diseño y reglas de seguridad](docs/DESIGN.md)
