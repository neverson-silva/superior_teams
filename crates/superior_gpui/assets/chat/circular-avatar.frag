#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
};
layout(binding = 1) uniform sampler2D source;

void main() {
    vec4 color = texture(source, qt_TexCoord0);
    vec2 centered = qt_TexCoord0 - vec2(0.5);
    float distanceFromCenter = length(centered);
    float antialiasWidth = max(fwidth(distanceFromCenter), 1.0 / 4096.0);
    float coverage = 1.0 - smoothstep(0.5 - antialiasWidth, 0.5 + antialiasWidth, distanceFromCenter);
    color *= coverage;
    fragColor = color * qt_Opacity;
}
