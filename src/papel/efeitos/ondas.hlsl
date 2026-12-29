// Ondas: mar calmo ao entardecer, em camadas, com o sol se pondo.
// prop[0] = cor do céu, prop[1].x = altura das ondas, prop[2].x = sol.

float onda(float x, int i, float f) {
    float a = 6.2831853;
    float frente = 2.2 + 1.1 * i;
    return sin(x * (13 - 1.6 * i) + i * 2.1 + a * gira(1200 + i * 240))
        + 0.55 * sin(x * (23 - 2.3 * i) - i * 4.7 - a * gira(1700 + i * 310))
        + 0.6 * (ruido(float2(x * frente * 2 + roda(60 + i * 20, 2.0).x, i * 9.0 + roda(60 + i * 20, 2.0).y)) - 0.5);
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float largura = tamanho.x / tamanho.y;
    const float horizonte = 0.56;
    float3 quente = prop[0].rgb;
    float3 alto = quente * float3(0.08, 0.09, 0.3) + float3(0.015, 0.02, 0.085);
    float3 meio = quente * float3(0.45, 0.25, 0.55) + float3(0.04, 0.02, 0.1);
    float3 baixo = saturate(quente * 1.05 + float3(0.08, 0.04, 0.0));
    float2 sol = float2(largura * 0.64, horizonte - 0.035);
    float ligado = prop[2].x;

    float3 cor;
    if (p.y < horizonte + 0.02) {
        float h = p.y / horizonte;
        cor = lerp(alto, meio, smoothstep(0.1, 0.7, h));
        cor = lerp(cor, baixo, smoothstep(0.6, 1.0, h));
        float d = length(p - sol);
        cor += float3(1.0, 0.62, 0.3) * ligado * (0.35 * exp(-d * 7) + 0.3 * exp(-d * 22));
        cor = lerp(cor, lerp(float3(1.0, 0.9, 0.62), float3(1.0, 0.55, 0.32), smoothstep(sol.y - 0.09, horizonte, p.y)), smoothstep(0.093, 0.089, d) * ligado);
        // nuvens compridas, iluminadas por baixo
        float n = fbm(float2(p.x * 1.7, p.y * 13) + roda(9, 1.3));
        float nuvem = smoothstep(0.48, 0.78, n) * smoothstep(0.08, 0.28, p.y) * smoothstep(horizonte - 0.01, 0.4, p.y);
        cor = lerp(cor, lerp(meio * 0.7, baixo * 1.1, smoothstep(0.15, 0.5, p.y) * smoothstep(0.75, 0.5, n)), nuvem * 0.85);
        // estrelas no alto
        float2 q = p / 0.03;
        float4 s = sorte4(int2(floor(q)));
        if (s.z < 0.08) cor += smoothstep(1.4, 0.2, length((frac(q) - 0.2 - 0.6 * s.xy) * 0.03) * tamanho.y) * 0.5 * s.w * smoothstep(0.3, 0.05, p.y);
    } else cor = baixo;

    float3 fundo = quente * float3(0.05, 0.09, 0.2) + float3(0.006, 0.018, 0.055);
    const float topo[6] = { 0.565, 0.592, 0.635, 0.70, 0.79, 0.90 };
    [loop] for (int i = 0; i < 6; i++) {
        float amp = (0.0016 + 0.0026 * i + 0.00035 * i * i) * prop[1].x;
        if (p.y < topo[i] - amp * 2.2) break; // as próximas começam ainda mais embaixo
        float y = topo[i] + amp * onda(p.x, i, 1);
        float d = p.y - y;
        float cobre = smoothstep(-0.0012, 0.0012, d);
        if (cobre <= 0) continue;
        float f = i / 5.0;
        float espessura = 0.03 + 0.14 * f;
        float3 agua = lerp(lerp(baixo * 0.55 + meio * 0.45, fundo, pow(f, 0.55)), fundo * (0.75 - 0.35 * f), saturate(d / espessura));
        // fio de luz na crista e reflexos do sol
        float coluna = exp(-pow((p.x - sol.x) / (0.045 + 0.22 * f), 2)) * ligado;
        agua += lerp(baixo, float3(1.0, 0.82, 0.55), coluna) * exp(-max(d, 0) / (0.0018 + 0.0022 * f)) * (0.16 + 0.55 * coluna);
        float2 g = float2(p.x * (90 - 55 * f) + roda(200 + i * 40, 3.0).x, p.y * (520 - 340 * f) + roda(200 + i * 40, 3.0).y);
        agua += float3(1.0, 0.68, 0.38) * coluna * smoothstep(0.62, 0.85, ruido(g)) * 0.75;
        cor = lerp(cor, agua, cobre);
    }
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.35 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
