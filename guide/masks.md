# Masks

A mask makes a node work on part of the photo.

![Clarity used only on the sky, with an orange badge for its mask](images/masks.webp)

## Adding one

Right-click a node and choose **Mask…**, or point at the node and click the small orange strip on its
top edge. Then pick what kind:

| Mask | Covers |
|---|---|
| Paint | what you paint |
| Gradient | one side of the photo, fading out |
| Radial gradient | an oval, fading out |
| Luminance range | the bright parts, the dark parts, or anything between |
| Colour range | one colour, such as a blue sky |
| Shape | an outline you draw |

The mask opens with its settings, and the photo is tinted orange where it covers. Press
<kbd>Esc</kbd> to go back to the nodes. The mask stays on its node as a small orange badge. Click the
badge to open it again.

## Drawing

Select the mask, then draw on the photo:

- **Paint:** drag to paint, and hold <kbd>Alt</kbd> to erase. The size and softness are in its settings.
- **Shape:** click to add points, and drag while adding for a curve. Drag a point to move it, or
  right-click to remove it.

## Using one mask twice

Under **Mask… › Use existing** you'll find every mask in this photo. A mask used by two nodes is
shared, so changing it changes both. Right-click its badge and choose **Make a separate copy for this
node** to split them.

A node can also have several masks. It then works wherever any of them covers.

## Softening, growing, combining

Open a mask and right-click its card:

- **Add Mask Filter** grows or shrinks it, blurs it, or turns it inside out.
- **Add Merge** combines it with a second mask: add it, cut it out, or keep only where they overlap.
