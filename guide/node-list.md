# Every node

The order here is the one in the add menu. Settings from −100 to 100 do nothing at 0 unless noted.

## Geometry

| Node | What it does |
|---|---|
| **Lens** | Corrects distortion, colour fringes and dark corners, using the profile of your lens. RAW files start with one. Cameras correct their own JPEGs. |
| **Crop & Level** | Crops and straightens. See [Crop & Level](crop.md). |
| **Transform** | Corrects perspective (Vertical, Horizontal), and rotates, stretches, scales or shifts the photo. |

## Light and colour

| Node | What it does |
|---|---|
| **White Balance** | Temperature and Tint. **Pick neutral** lets you click something grey in the photo. |
| **Exposure** | Brightness in stops, from −3 to +3, with Whites and Blacks for the two ends. |
| **Contrast** | Contrast, Shadows and Highlights, with a choice of curve: Film, Linear or Soft. |
| **Tone Curve** | A curve for brightness that leaves colours alone. Click to add a point, right-click to remove it. The photo's histogram is behind it. |
| **Clarity** | Local contrast at three sizes: **Texture** for fine detail, **Clarity** for shapes, **Dehaze** for the whole scene. |
| **Vibrance** | Saturation, and Vibrance, which leaves strong colours mostly alone. |
| **Colour Mixer** | Hue, saturation and brightness of eight colours, each on its own. |
| **Black & White** | Turns the photo black and white. Eight sliders set how light each colour becomes. |
| **Colour Grading** | Tints the shadows, midtones and highlights. |
| **Grade** | Nuke's Grade: black and white point, lift, gain, multiply, offset and gamma. |
| **Colour Correct** | Nuke's ColorCorrect: saturation, contrast, gamma, gain and offset, for the whole photo or only its shadows, midtones or highlights. |

Grade and Colour Correct work on the light itself, so a Gain of 2 is one stop brighter. Their
neutral value is 1 for anything that multiplies.

## Detail and effects

| Node | What it does |
|---|---|
| **Sharpen** | Amount and Radius. **Masking** keeps it off smooth areas such as skies. |
| **Noise Reduction** | Brightness noise and colour noise, separately. |
| **Burn sky** | Darkens from one edge, or all round. |
| **Vignette** | Darkens or lightens the corners. |
| **Grain** | Simple grain. For a film's own grain use Film. |
| **Film** | Exposes, develops and prints a film. See [Film](film.md). |
| **Look** | The curve that turns a RAW file's light into a picture. Every RAW needs one, or a Film, which does the same job. [More about it](raw.md). |

## Finishing

| Node | What it does |
|---|---|
| **Border** | A white, warm white or black border, the same all round or different on each side. |
| **Label** | A line of text, in a corner or in the border. `{filename}` and `{date}` fill themselves in. |
| **Reformat** | Resizes to an exact format: Instagram, story, 4K, A4 and others, or your own. It crops to fill, or adds bars to fit. |

## Made from the canvas

| Node | What it does |
|---|---|
| **Preset** | Runs a preset as one step. Choose **Preset…** in the add menu. See [Presets](presets.md#a-preset-as-a-single-node). |
| **Blend** | Mixes a branch back into its column. |
| **Switch** | Shows the column or the branch. See [Branches](branches.md#bringing-it-back). |

## Masks

| Mask | Settings |
|---|---|
| **Paint** | Brush size, hardness, opacity, erase |
| **Gradient** | Angle, position, feather |
| **Radial gradient** | Centre, width, height, feather |
| **Luminance range** | The darkest and brightest it covers, smoothness |
| **Colour range** | The hue, how far around it, the least saturation, smoothness |
| **Shape** | Feather |
| **Mask Filter** | Grow or shrink, blur, invert |
| **Merge** | Union, add, subtract, intersect, multiply or difference with a second mask |

Each of the first six can also be inverted. See [Masks](masks.md).
