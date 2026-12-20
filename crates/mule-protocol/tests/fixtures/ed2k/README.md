# Corpus de fixtures eD2K pasivas (fase 5)

Este directorio contiene el conjunto controlado de fixtures binarias para la validación de los decodificadores de solo lectura y el endurecimiento adversario del protocolo eD2K en eMuleRust.

---

## 1. Estructura del corpus

```text
fixtures/ed2k/
├── README.md
├── manifest.json
├── hello_v1_minimal.bin
├── hello_v1_tags.bin
├── hello_answer.bin
├── file_status.bin
└── malformed/
    ├── hello_truncated_header.bin
    ├── hello_truncated_tag.bin
    ├── oversized_string.bin
    ├── too_many_tags.bin
    └── unsupported_protocol_0xd4.bin
```

---

## 2. Clasificación de las fixtures

Conforme a los requisitos arquitectónicos de la fase 5, cada fixture se clasifica según su procedencia:

1. **Construidas a mano a partir de una especificación**:
   - `hello_v1_minimal.bin`: trama `OP_HELLO` estándar mínima (hash de 16 bytes, Client ID, puerto, 0 etiquetas, 0.0.0.0:0).
   - `file_status.bin`: trama `OP_FILESTATUS` con 12 partes y máscara binaria de 2 bytes (`0xFF, 0x0F`).
2. **Derivadas de las fuentes de referencia eMule/aMule**:
   - `hello_v1_tags.bin`: saludo tomado de las especificaciones de eMule/aMule (`CUpDownClient::SendHelloPacket`) con etiquetas especiales (nombre, versión de eMule) y una etiqueta de texto estándar (`prt`), además de la dirección del servidor.
   - `hello_answer.bin`: respuesta `OP_HELLO_ANSWER` típica de un par eMule remoto con etiqueta de nombre.
3. **Entradas deliberadamente malformadas (hostiles y adversarias)**:
   - `malformed/hello_truncated_header.bin`: cabecera incompleta (< 5 bytes).
   - `malformed/hello_truncated_tag.bin`: etiqueta que declara 20 bytes de cadena pero se trunca tras 4 bytes.
   - `malformed/oversized_string.bin`: cadena de 1500 bytes que excede el techo estricto configurado (1024 bytes).
   - `malformed/too_many_tags.bin`: contador de etiquetas de 300 que excede el límite máximo (256 etiquetas).
   - `malformed/unsupported_protocol_0xd4.bin`: trama que usa el protocolo comprimido `0xD4`, que debe rechazarse explícitamente antes de auditar la descompresión.

---

## 3. Contrato de compatibilidad mediante `manifest.json`

El archivo `manifest.json` actúa como contrato formal de compatibilidad:
- Cada archivo binario queda fijado por su huella criptográfica SHA-256 (`sha256`).
- El resultado esperado (`expected`) y los detalles contextuales (`expectedDetails`) especifican el comportamiento exacto exigido a los decodificadores: estructura decodificada para los casos válidos, o tipo de error, desplazamiento y contexto para los casos malformados.
