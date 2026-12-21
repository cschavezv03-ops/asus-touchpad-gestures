# Diseño

Objetivo: reproducir en Linux/GNOME los "Smart Gesture" de ASUS para Windows 11
(ASUS FAQ 1041464) sin poner en riesgo el sistema ni el touchpad.

| Gesto (1 dedo salvo indicación) | Windows (ASUS) | Aquí | Teclas emitidas |
|---|---|---|---|
| Borde izquierdo, vertical | Volumen | Volumen (arriba = subir) | KEY_VOLUMEUP / KEY_VOLUMEDOWN |
| Borde derecho, vertical | Brillo | Brillo (arriba = subir) | KEY_BRIGHTNESSUP / KEY_BRIGHTNESSDOWN |
| Borde superior, horizontal | Avanzar/retroceder vídeo | Seek MPRIS de GNOME (derecha = avanzar) | KEY_FASTFORWARD / KEY_REWIND |
| Desde la esquina superior derecha hacia dentro | ScreenXpert | Ajustes rápidos de GNOME | Super+S |
| Toque con 4 dedos | Centro de actividades | Notificaciones de GNOME | Super+V |

ScreenXpert no existe en Linux. Los deslizamientos de 3/4 dedos los gestiona
GNOME y NO se tocan.

## Reglas de seguridad (no negociables)

1. El touchpad se abre en SOLO LECTURA. Nunca EVIOCGRAB, nunca escribir en él.
2. No se modifican paquetes, kernel, udev, PAM, gsettings ni extensiones GNOME.
3. Las acciones se emiten con un teclado virtual uinput que declara únicamente
   las teclas necesarias. GNOME las procesa como teclas multimedia normales.
4. Servicio de sistema muy aislado (sin capabilities, sin red, sin home).
5. Si el demonio muere, el touchpad funciona exactamente igual que antes.
6. Toda tecla pulsada se suelta siempre, también en errores y al terminar.

## Por qué el puntero no se mueve

libinput (`tp_init_palmdetect_edge`) clasifica como palma los toques que nacen
en los min(8 mm, 8 %) laterales o en el 5 % superior y no mueve el puntero.
Nuestras zonas deben quedar siempre DENTRO de esos límites.
