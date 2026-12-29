// Grade: pôr do sol de fliperama, com montanhas de arame e um chão quadriculado que avança.
// prop[0] = cor da grade, prop[1] = cor do sol, prop[2].x = montanhas.

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float largura = tamanho.x / tamanho.y;
    float x = p.x - largura * 0.5;
    const float horizonte = 0.62;
    float3 linha = prop[0].rgb, astro = prop[1].rgb;
    float px = 1.0 / tamanho.y;
    float3 cor;

    if (p.y < horizonte) {
        float h = p.y / horizonte;
        cor = lerp(float3(0.012, 0.005, 0.045), float3(0.1, 0.015, 0.16), smoothstep(0.2, 0.75, h));
        cor = lerp(cor, linha * 0.45 + float3(0.05, 0.0, 0.05), smoothstep(0.65, 1.0, h));
        float2 q = p / 0.028;
        float4 s = sorte4(int2(floor(q)));
        if (s.z < 0.14) cor += smoothstep(1.3, 0.2, length((frac(q) - 0.2 - 0.6 * s.xy) * 0.028) * tamanho.y)
            * (0.25 + 0.5 * s.w) * (0.75 + 0.25 * sin(6.2831853 * (gira(2000 + int(s.x * 4000)) + s.y))) * smoothstep(0.85, 0.35, h);
        float2 d = float2(x, p.y - 0.42);
        float l = length(d);
        cor += astro * (0.22 * exp(-l * 4.5));
        float disco = smoothstep(0.21 + px, 0.21 - px, l);
        // as frestas descem pelo sol e engrossam perto do horizonte
        float baixo = saturate((d.y + 0.03) / 0.24);
        float fase = frac((d.y) * 28 - gira(5400));
        disco *= 1 - smoothstep(-0.02, 0.02, d.y) * step(fase, 0.12 + 0.55 * baixo);
        float3 sol = lerp(saturate(astro * 0.5 + float3(0.55, 0.55, 0.1)), astro * float3(1.0, 0.45, 0.9), smoothstep(-0.2, 0.17, d.y));
        cor = lerp(cor, sol, disco);
        [branch] if (prop[2].x > 0.5) {
            // duas serras de triângulos, com um vale no meio para o sol
            float vale = smoothstep(0.1, 0.75, abs(x));
            const float passo = 0.11;
            float g = x / passo;
            int i = int(floor(g));
            float f = frac(g);
            float a = (0.03 + 0.2 * sorte(int2(i, 5))) * smoothstep(0.1, 0.75, abs(i * passo));
            float b = (0.03 + 0.2 * sorte(int2(i + 1, 5))) * smoothstep(0.1, 0.75, abs((i + 1) * passo));
            float crista = horizonte - lerp(a, b, f);
            if (p.y > crista) {
                float alt = (horizonte - p.y) / max(horizonte - crista, 0.001);
                // arestas: a crista, as descidas até o meio e uma curva de nível
                float2 de = float2(f * passo, p.y - (a > b ? horizonte - a : horizonte));
                float2 ate = float2(passo, a > b ? a : -b);
                float ar = min(p.y - crista, length(de - ate * saturate(dot(de, ate) / dot(ate, ate))));
                ar = min(ar, min(f, 1 - f) * passo);
                ar = min(ar, abs(alt - 0.5) * (horizonte - crista));
                cor = float3(0.028, 0.006, 0.07) + linha * 0.12 * (1 - alt);
                cor += lerp(linha, float3(0.25, 0.75, 1.0), 0.55) * (smoothstep(px * 1.6, 0.0, ar) * 0.75 + 0.1 * exp(-ar / (px * 6))) * vale;
            }
        }
    } else {
        float d = p.y - horizonte;
        float z = 0.16 / (d + 0.002);
        float2 g = float2(x * z * 5.0, z * 5.0 + frac(gira(21600)));
        // distância até a linha mais próxima, em pontos, pela derivada da perspectiva
        float2 deriv = 5.0 * z * px * float2(1 + abs(x) / (d + 0.002), 1 / (d + 0.002));
        float2 dist = abs(frac(g + 0.5) - 0.5) / deriv;
        float2 nucleo = smoothstep(1.8, 0.3, dist);
        float2 halo = exp(-dist / 7.0) * 0.35;
        float2 some = saturate(0.45 / deriv / 6.0); // some antes de virar moiré
        float v = dot((nucleo + halo) * some, 1.0);
        cor = lerp(float3(0.02, 0.004, 0.05), float3(0.06, 0.008, 0.11), smoothstep(0.0, 0.35, d));
        cor += astro * 0.35 * exp(-x * x * 18) * exp(-d * 6); // reflexo do sol
        cor = lerp(cor, saturate(linha * 1.1 + 0.08), saturate(v));
    }
    float brasa = exp(-abs(p.y - horizonte) * 55);
    cor += (linha * 0.6 + 0.25) * brasa * 0.65;
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.4 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
