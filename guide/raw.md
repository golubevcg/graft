# RAW files and colour

## Which files open

- **RAW:** CR2, CR3, CRW (Canon), NEF, NRW (Nikon), ARW, SR2, SRF (Sony), RAF (Fujifilm), ORF
  (Olympus and OM System), RW2 (Panasonic), PEF (Pentax), DNG, 3FR, IIQ, RWL, SRW, X3F and some
  older ones. [LibRaw](https://www.libraw.org/supported-cameras) reads them, and its site lists the
  cameras.
- **Pictures:** JPEG, PNG, TIFF and WebP.

Graft is tested with files from Canon, Nikon, Sony, Fujifilm, Olympus, Panasonic, Ricoh and an iPhone.
DNG files with lossy or JPEG XL compression don't open yet. The newest iPhones' ProRAW can be one of
those.

## What a RAW file starts with

A RAW file holds the light the sensor saw, not a finished picture. Cameras turn it into one
without telling you. Graft does it with nodes, so you can see and change each part:

- **Lens** corrects the lens, if its profile is known.
- **Noise Reduction** takes out colour speckles, and **Sharpen** adds a little sharpness.
- **Exposure** starts at whatever makes the photo about as bright as your camera showed it. A value
  such as `Exp +1.2` on a new photo is normal, and differs between cameras.
- **Film**, set to None, gives the standard contrast curve. Other presets use a **Look** node for it.

Remove the last one and the photo looks flat and dull. That is what the sensor saw.

Lost highlights are rebuilt from the colours that survived, so a blown-out sky keeps a hint of colour.

## Colour

Graft works in a wide colour space (Rec. 2020) with floating-point light values. Nothing is
clipped between nodes: brightness pushed too far by one can be pulled back by the next.

The viewer uses your screen's colour profile, as set in Windows. If colours look wrong on one screen
only, check its profile there.
