// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
import module from "../pkg/mail_servitor.wasm";

const chunkSize = 64 * 1024;
const decoder = new TextDecoder();

function run(header, raw) {
  let memory;
  let offset = 0;
  let phase = "header";
  let result;
  const guest = new WebAssembly.Instance(module, {
    bboxy: {
      recv(port, portLen, ptr, cap) {
        if (decoder.decode(new Uint8Array(memory.buffer, port, portLen)) !== "jobs")
          return -2;
        let bytes;
        if (phase === "header") {
          bytes = header;
          phase = "mime";
        } else if (offset < raw.length) {
          bytes = raw.subarray(offset, offset + chunkSize);
          offset += bytes.length;
        } else if (phase === "mime") {
          phase = "done";
          return 0;
        } else {
          return -1;
        }
        if (bytes.length > cap) throw new Error("Oversized MIME Servitor port message");
        new Uint8Array(memory.buffer, ptr, bytes.length).set(bytes);
        return bytes.length;
      },
      send(port, portLen, ptr, len) {
        if (decoder.decode(new Uint8Array(memory.buffer, port, portLen)) !== "results")
          return -1;
        result = new Uint8Array(memory.buffer, ptr, len).slice();
        return 0;
      },
    },
  });
  memory = guest.exports.memory;
  guest.exports.frame(0);
  if (result === undefined) throw new Error("MIME Servitor returned no result");
  return result;
}

export function summary(raw) {
  return JSON.parse(decoder.decode(run(Uint8Array.of(83), raw)));
}

export function validSender(raw, expected) {
  const address = new TextEncoder().encode(expected);
  const header = new Uint8Array(1 + address.length);
  header[0] = 86;
  header.set(address, 1);
  return run(header, raw)[0] === 1;
}
