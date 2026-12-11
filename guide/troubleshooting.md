# Problems and limits

## Graft doesn't start

A message should say why. If it mentions your graphics card, update its driver first. To try the
other graphics system, start Graft from a terminal:

```
graft --backend dx12
graft --backend vulkan
```

On Linux Graft needs a Vulkan driver: see [Install](install.md#linux).

## Graft crashed

Your edits are saved as you go, so at most the last moment is lost. Crashes are written to
`crash.log` in [Graft's app data](files.md#everything-else). Please [report it](https://github.com/golubevcg/graft/issues) with the end
of that file and what you were doing.

## My sliders do nothing

Look at the rings on the right of the nodes. The filled one marks the node whose result you're
seeing, and nothing after it shows. Click the last node's ring.

Also check that the eye under the photo isn't on. It shows the photo without edits.

## The photo is sharper a moment later

Graft draws a smaller version while you drag a slider and the full one when you stop. Fujifilm RAW
files also open quickly first and get better a second or two later.

## Large photos are slow

All the work is done on the graphics card, and its memory is what runs out first. Each node
that changes the photo keeps its result, so a long edit on a 60-megapixel file needs several
gigabytes. Closing other programs that use the card helps.

## What Graft can't do yet

- Promise anything on macOS and Linux. Those versions are experimental.
- Retouch or clone.
- Find the sky or a person by itself to mask them.
- Read or write Lightroom's edits and star ratings (XMP).
- Print.

This is a first version made by one person, so expect rough edges. If something you need is missing,
[say so](https://github.com/golubevcg/graft/issues).
