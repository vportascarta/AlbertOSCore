# Guía de uso

AlbertOS es una pantalla táctil con la que se habla. Responde con el modelo de lenguaje que elijas y controla la casa mediante módulos.

- [Aplicación o sistema completo](#aplicación-o-sistema-completo)
- [Qué necesitas](#qué-necesitas)
- [Instalar](#instalar)
- [Primer arranque](#primer-arranque)
- [Configurar el asistente, la voz y los módulos](#configurar-el-asistente-la-voz-y-los-módulos)
- [En el día a día](#en-el-día-a-día)
- [Actualizar](#actualizar)
- [Tus datos](#tus-datos)
- [Solución de problemas](#solución-de-problemas)

## Aplicación o sistema completo

AlbertOS se usa de dos maneras y reconoce por sí solo cuál:

| | Aplicación | Sistema completo |
| --- | --- | --- |
| Para | Tu ordenador, en una ventana | Un dispositivo en la pared, dedicado solo a esto |
| Instalación | Ejecutar el programa | Escribir la imagen en el disco, que se borra |
| Asistente, voz, módulos, widgets, historial | Sí | Sí |
| Wi-Fi, hora, SSH, restablecimiento de fábrica | En el sistema del ordenador | En la pantalla o en la administración |
| Actualizaciones | Sustituyendo el programa | Firmadas, por la red o con una memoria USB |
| Teclado en pantalla | No, el ordenador tiene el suyo | Sí |
| Datos cifrados | Según el ordenador | Sí, con un chip TPM 2 |

**Ajustes > Acerca de** indica en qué modo estás. Lo que sigue describe el sistema completo; en la aplicación, los ajustes que faltan son los que ya gestiona el ordenador.

## Qué necesitas

| Elemento | Detalle |
| --- | --- |
| Mini PC | x86\_64 de unos diez años como máximo, arranque UEFI, Secure Boot desactivado, 2 GB de memoria, disco de 4 GB o más |
| Pantalla | Táctil, de al menos 800 × 480, en horizontal. La imagen crece con la pantalla, y las tarjetas pasan de una columna a cuatro en 4K |
| Red | Cable Ethernet, o Wi-Fi con un chip Intel reciente |
| Sonido | Micrófono y altavoz USB o integrados, para hablar. Sin ellos, se escribe |
| Chip TPM 2 | Opcional. Si está presente, cifra los datos del dispositivo |
| Un modelo de lenguaje | [Ollama](https://ollama.com) en un ordenador de la casa, o un servicio en línea |
| Servicios de voz | Opcionales: transcripción, síntesis, palabra de activación |

El dispositivo no calcula ni el modelo ni la voz: de eso se encarga otro ordenador de la red o un servicio en línea.

### Preparar los servicios de la casa

En el ordenador que hará los cálculos, con Docker. Estos servicios no tienen contraseña ni cifrado: mantenlos en tu red.

```sh
# Transcripción: tu voz en texto
docker run -d --restart unless-stopped -p 10300:10300 -v whisper:/data rhasspy/wyoming-whisper --model small-int8 --language es
```

```sh
# Síntesis: la voz de Albert
docker run -d --restart unless-stopped -p 10200:10200 -v piper:/data rhasspy/wyoming-piper --voice es_ES-davefx-medium
```

```sh
# Palabra de activación, opcional: abrir el micrófono sin tocar la pantalla
docker run -d --restart unless-stopped -p 10400:10400 rhasspy/wyoming-openwakeword
```

Para Ollama, descarga un modelo que sepa llamar a herramientas (`ollama pull qwen3:8b`) y haz que escuche en la red con la variable `OLLAMA_HOST=0.0.0.0`.

## Instalar

Descarga la [imagen de instalación](./#version) y descomprímela: obtendrás `albertos-x86_64.img`.

> **Esta operación borra todo el disco del mini PC.** Comprueba dos veces el nombre del disco.

1. Copia `albertos-x86_64.img` en una memoria USB.
2. Arranca el mini PC desde otra memoria con un Linux de prueba, por ejemplo Ubuntu, sin instalarlo.
3. En los ajustes de la BIOS, desactiva Secure Boot.
4. Abre un terminal y localiza el disco interno:

   ```sh
   lsblk -o NAME,SIZE,MODEL
   ```

5. Escribe la imagen, sustituyendo `DISCO` por ese nombre, por ejemplo `nvme0n1` o `sda`:

   ```sh
   sudo dd if=albertos-x86_64.img of=/dev/DISCO bs=4M status=progress conv=fsync
   ```

6. Apaga, retira las memorias y vuelve a encender. Aparece la bienvenida.

En el primer arranque, AlbertOS crea el espacio de datos en el resto del disco y lo cifra si la máquina tiene un chip TPM 2.

### Como aplicación, sin borrar nada

Hacen falta Rust ([rustup.rs](https://rustup.rs)) y el código fuente.

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

Es una casa imaginaria, con un modelo y una voz falsos. Para usarla con tus servicios reales:

```sh
scripts/build-modules.sh ~/.local/share/albertos/modules
```

```sh
cargo run --release -p albertos
```

## Primer arranque

1. **Idioma.** Elige el tuyo en la lista: lo que sigue aparece enseguida en ese idioma.
2. **Código de administración.** Elige uno de al menos 6 letras o cifras. Protege la página donde se configura todo.
3. **Red.** Con un cable ya conectado, este paso se omite. Si no, elige tu Wi-Fi. Si no hay ni Wi-Fi ni cable, la pantalla lo indica y continúa sola en cuanto un cable responde.
4. **Sonido.** Elige el altavoz y el micrófono en sus listas y pruébalos: se reproduce un sonido, y lo que dices al micrófono se vuelve a oír. Ajusta el volumen y la sensibilidad del micrófono con los controles deslizantes. Todo se cambia después en **Ajustes > Sonido**.
5. **Código QR.** Escanéalo con un teléfono de la misma red: abre la página de administración.

El navegador avisa de que la conexión no es segura: el dispositivo ha creado su propio certificado. Elige «Avanzado» y luego «Continuar». Para comprobar que hablas de verdad con tu dispositivo, compara la huella del certificado con la de **Ajustes > Acerca de**.

## Configurar el asistente, la voz y los módulos

Abre la dirección que aparece en **Ajustes > Acerca de**, o `https://albertos.local:8080` si tu red conoce ese nombre. Nada se aplica antes de pulsar **Guardar**.

### Asistente

| Proveedor | Qué rellenar |
| --- | --- |
| Ollama | Dirección `http://ordenador:11434/v1` y nombre del modelo |
| Claude, OpenAI, OpenRouter, Gemini | Clave de API y modelo. Tus peticiones van entonces a ese servicio, y la pantalla lo indica |
| Otro servicio compatible con OpenAI | Dirección, modelo y clave |

Un **modelo de reserva** toma el relevo si el primero falla. Las **instrucciones adicionales** describen tu casa o el tono que quieres.

### Voz

Indica la dirección de cada servicio: `ordenador:10300` para la transcripción, `:10200` para la síntesis, `:10400` para la palabra de activación. Sin transcripción, se escribe; sin síntesis, las respuestas se quedan en la pantalla.

### Módulos

Un módulo añade capacidades. Un dispositivo nuevo no tiene ninguno: **Instalar un módulo** añade un archivo `.wasm`.

1. Lee lo que pide el módulo: las direcciones a las que quiere conectarse y sus herramientas.
2. **Autorizar este módulo.** Solo puede conectarse a las direcciones que permitas.
3. Rellena sus ajustes y elige para cada herramienta: **Libre**, **Preguntar en la pantalla** o **Desactivado**.

Si el archivo de un módulo cambia, este se detiene y vuelve a pedir tu autorización.

**Home Assistant:** en tu perfil de Home Assistant, página Seguridad, crea un token de acceso de larga duración. Pégalo en el módulo junto con la dirección y elige las entidades visibles y controlables, por ejemplo `light.*, climate.salon`. **Entidades mostradas permanentemente** elige las de la página de reposo; vacío, muestra las 40 primeras, una tarjeta por área de Home Assistant. Una entidad oculta en Home Assistant no se muestra ni la encuentra el asistente, y cada sensor conserva la precisión de visualización elegida allí. Las cerraduras, alarmas, garajes y escenas siempre piden un toque en la pantalla: el asistente no puede accionarlas por sí solo. Las escenas se pueden liberar en los ajustes.

Para regular un aparato desde su tarjeta, añádelo a las **entidades controlables**, en la herramienta **Controlar un dispositivo**: `light.*, fan.*, climate.*, media_player.*, cover.*`. Una luz regulable, un ventilador de varias velocidades, un termostato o un reproductor tendrán entonces su control deslizante y sus botones. Encendida, una luz de color tiene además botones bajo su control, para pasar de la intensidad al color o al blanco, cálido o frío. El asistente también sabe hacerlo: «Pon el salón en azul». Otros aparatos también tienen controles: posición e inclinación de una persiana, humedad, número o lista (`humidifier.*, number.*, select.*, input_number.*, input_select.*`), aspiradora (`vacuum.*`), actualización (`update.*`) y alarma (`alarm_control_panel.*`). Las actualizaciones y las alarmas siempre piden confirmación. Una alarma que exige un código se controla en Home Assistant.

Instala solo módulos cuyo autor conozcas: un módulo autorizado lee sus ajustes y puede enviarlos a las direcciones que le has permitido.

## En el día a día

- **Hablar:** toca **Hablar** o di la palabra de activación. Vuelve a hablar para interrumpir una respuesta.
- **Escribir:** el botón del teclado abre un teclado en pantalla. El texto aparece encima de las teclas y solo se envía con ✓.
- **Seguir la conversación:** si Albert hace una pregunta, vuelve a escuchar solo. Cámbialo en **Ajustes > Conversación**: siempre, o nunca.
- **Vuelta al reposo:** tras un minuto sin actividad, la conversación se cierra.
- **Sonidos:** dos notas ascendentes indican que te toca hablar, un latido suave que Albert está pensando, tres notas vivas que una acción está hecha, dos notas descendentes que has cancelado. **Ajustes > Notificaciones > Sonidos** los silencia todos.
- **Historial:** relee una conversación, busca una palabra o una fecha («23 de diciembre»), borra una o todas. También desaparecen de la administración, y Albert las olvida.
- **Botones de confirmación:** una acción delicada espera dos minutos como máximo y luego se cancela.

### Temporizadores, recordatorios y comprobaciones

Pídelos hablando o escribiendo:

| Tú dices | Albert |
| --- | --- |
| «Pon diez minutos para la pasta» | Muestra una cuenta atrás bajo la hora y luego suena, con dos segundos de pausa entre cada tono, hasta que lo pares, un minuto como máximo |
| «Recuérdame sacar la basura todos los martes a las 20 h» | Muestra y lee el recordatorio a esa hora. **En 10 min** lo aplaza |
| «Comprueba la casa cada hora y dime si hay algo que hacer» | Trabaja en silencio. Solo llega una notificación si hay algo que señalar, y desaparece cuando el problema se resuelve |
| «Añade cinco minutos», «cancela el recordatorio del dentista», «¿qué hay previsto?» | Modifica o enumera |

Las notificaciones se abren tocando el indicador bajo la hora, deslizando el dedo desde la parte superior de la pantalla o haciendo clic en la barrita blanca de arriba. Allí también está lo que viene después. **Hablar de ello** abre una conversación sobre lo que ha encontrado una comprobación.

- **Tras un apagado o un corte de luz**, los temporizadores y recordatorios se reanudan. Lo que venció entretanto se anuncia como perdido.
- **Una comprobación usa tu modelo cada vez.** Con un servicio en línea, se factura: elige el intervalo en consecuencia, 5 minutos como mínimo.
- **Una comprobación puede actuar** con las herramientas que dejes libres, como apagar una luz. Una cerradura esperará siempre tu toque: la notificación lo indica.
- **Para que no te molesten**, elige tus horas: consulta [No molestar](#no-molestar).

### No molestar

Durante ese periodo, las notificaciones esperan en el panel: sin aviso, sin sonido y sin lectura en voz alta. Aparece una luna cerca de la hora. Siempre puedes hablar con Albert. En **Ajustes > Notificaciones**, o en la administración:

- **Cuándo:** nunca, cada día entre dos horas (de 22 h a 7 h al principio), o desde ahora hasta que lo pares.
- **Dejar sonar temporizadores y recordatorios:** activado al principio, ya que tú elegiste la hora.
- **Apagar la pantalla:** se pone negra tras 5 minutos sin tocarla. Un toque la despierta sin accionar lo que hay debajo; tu voz o un temporizador también. Vuelve a dormirse 5 minutos después.

Con el sistema completo, también se apaga la retroiluminación de una pantalla integrada. Un monitor HDMI sigue encendido y solo muestra negro.

### Notificaciones de los módulos

Un módulo puede avisarte por sí mismo, por ejemplo de una cita o de un correo. Para cada tipo de notificación, elige en **Ajustes > Notificaciones** o en la tarjeta del módulo en la administración:

- **Mostrar y hacer sonar.**
- **Guardar en silencio:** te espera en el panel.
- **Analizar con el asistente:** la lee con tu instrucción, como «Dime si debo responder, ignora la publicidad», y solo muestra lo que importa. Usa tu modelo, 12 veces por hora como máximo.
- **No mostrar nada.**

Un correo puede contener una trampa dirigida al asistente. El análisis lo trata como simple texto y no tiene acceso a las herramientas. Permíteselas, en la administración, solo para una fuente que alimentes únicamente tú.

### Organizar la página de reposo

**Ajustes > Widgets > Mover los widgets** y arrastra cada widget. El ojo tachado lo oculta. **Listo** guarda la disposición.

En **Ajustes > Widgets**, el interruptor de un módulo sigue a sus widgets: se apaga con el último y se vuelve a encender con el primero.

### Ajustes de la pantalla

| Página | Para |
| --- | --- |
| Widgets | Mostrar, ocultar, mover |
| Conversación | Volver a escuchar e historial |
| Notificaciones | Sonidos, lectura en voz alta, no molestar y pantalla apagada, elección para cada tipo de notificación |
| Sonido | Micrófono y altavoz, volumen y sensibilidad, con prueba |
| Temas | Diez temas, cinco oscuros y cinco claros; animaciones reducidas |
| Idioma | Francés, inglés, español, italiano o portugués, para la pantalla, la voz, las respuestas y el registro. También en la bienvenida, y en la página de administración, en Pantalla |
| Red (sistema completo) | Direcciones y Wi-Fi |
| Fecha y hora | Zona horaria; en el sistema completo, hora automática o manual |
| Actualización (sistema completo) | Buscar, instalar, instalar por la noche |
| Acerca de | Dirección y código de administración, versión, restablecimiento de fábrica |

## Actualizar

En la aplicación, vuelve a compilar o sustituye el programa. Para el sistema completo:

- **Por la red:** un botón en **Ajustes > Actualización**. **Instalar por la noche** lo hace solo hacia las 3:30.
- **Dirección de las versiones:** la imagen suele traerla ya. Cámbiala en la administración, página **Dispositivo**; vacía, el dispositivo deja de buscar.
- **Con una memoria USB, sin Internet:** descarga la [actualización](./#version) y copia `albertos-x86_64-VERSION.raucb` en la raíz de una memoria FAT32, exFAT o ext4, sin cambiarle el nombre. Conéctala: la actualización se ofrece en **Ajustes > Actualización**.

El dispositivo rechaza una versión no firmada por el fabricante de tu imagen y cualquier versión más antigua. Si la nueva no arranca bien, vuelve por sí solo a la anterior. Tus ajustes se conservan.

## Tus datos

- Todo se queda en el dispositivo, salvo lo que envías a un servicio en línea que has elegido.
- El sonido del micrófono nunca se guarda.
- El historial guarda el texto y los widgets, sin fotos ni botones. Desactivar **Conservar el historial** borra las conversaciones y deja de guardarlas.
- El registro guarda los últimos 20 000 intercambios de los módulos, para resolver problemas. Puede aparecer en él el estado de tu casa. **Borrar conversaciones y registro**, en la administración, vacía ambos tras confirmarlo. Lo que se borra en la pantalla no lo afecta.
- Con un chip TPM, el disco extraído o copiado es ilegible. El dispositivo entero, en cambio, arranca sin pedir nada: quien se lo lleve sigue teniendo acceso a lo que muestra.

**Regalar o vender el dispositivo:** **Ajustes > Acerca de > Restablecer el dispositivo** borra ajustes, conversaciones, tokens, módulos añadidos, Wi-Fi y claves SSH. La versión del sistema sigue siendo la misma.

## Solución de problemas

| Problema | Qué hacer |
| --- | --- |
| Código de administración olvidado | Aparece en **Ajustes > Acerca de** |
| «Demasiados intentos» al entrar | Espera el tiempo indicado, de 30 segundos a 15 minutos |
| La página de administración no se abre | ¿Está AlbertOS en marcha? ¿La misma red? ¿La dirección empieza por `https://`? Compárala con **Acerca de** |
| El botón Hablar está atenuado | No hay ninguna transcripción configurada en **Voz** |
| No se reconoce un micrófono, una pantalla o un disco | En la página de administración, abre **Hardware** y luego **Copiar el informe** para pedir ayuda |
| Albert no oye nada | En **Ajustes > Sonido**, prueba el micrófono, sube la sensibilidad y luego otro dispositivo de la lista |
| «El servicio ha rechazado la petición» | Comprueba la dirección, el nombre del modelo y la clave en **Asistente** |
| Una respuesta es lenta o incorrecta | Administración, **Conversaciones**: ahí está cada paso, con su duración |
| Un módulo está «Averiado» | Su mensaje está en su tarjeta; el detalle, en **Registro** |
| Una comprobación programada no dice nada | Es normal si no hay nada que señalar. Administración, **Recordatorios y tareas** > **Lanzar ahora**, y lee el resultado en **Conversaciones** |
| Se rechaza una actualización | Archivo de otra fuente, más antiguo o con otro nombre |

Para ir más lejos, abre SSH en **Dispositivo** con tu clave pública y luego `ssh root@dirección`. SSH da todos los permisos: ciérralo después.
