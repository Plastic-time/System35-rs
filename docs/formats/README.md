# System 3.5 file formats

One file per format. Mark each claim:

- **observed**: seen directly in game files.
- **derived**: follows from observed facts.
- **inferred**: a hypothesis still to be checked.

Record the runtime's full SHA-256 and source release. A filename or embedded
version does not establish that an executable is unaltered. Record the SCO
header separately; the current Japanese disc and update use `S350`.

- [ALD archives](ald.md): volume and link tables, metadata and extraction.
- [Disc data files](iso9660.md): raw/cooked ISO 9660, names and loose overrides.
- [ASD saves and settings](asd.md): version 2 blocks, native stack frames, writable layouts and registry-to-file mapping.
- [SCO scenarios](sco.md): `S350` headers, native command signatures, CALI,
  messages, targets, data boundaries and byte-identical re-encoding.
- [S350 execution](vm.md): VM design, startup control flow, host effects and
  the current execution subset.
- [PMS images](images.md): headers, indexed decompression, palettes and inventory.
- [Indexed graphics](graphics.md): surfaces, drawing, fades, windows and text.
- [Desktop window and input](desktop.md): class, presentation, resizing and input polls.
- [Drawing and wait timing](time.md): PF/PW steps, CE intermediate copies, Y3 and timers.
- [Audio](audio.md): PCM effects, CD tracks, sound commands, discovery and software output.
