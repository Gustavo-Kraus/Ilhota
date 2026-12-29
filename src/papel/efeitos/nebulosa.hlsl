// Nebulosa: nuvens de gás em dobras, veios de poeira escura e estrelas.
// prop[0] = cor do gás, prop[1].x = densidade, prop[2].x = estrelas.

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float2 c = (pos.xy - 0.5 * tamanho) / tamanho.y;
    float3 gas = prop[0].rgb;
    float3 outra = gas.gbr * 0.85 + gas * 0.15; // cor vizinha no círculo

    float2 q = float2(fbm2(c * 1.7 + roda(48, 0.5)), fbm2(c * 1.7 + 5.2 + roda(72, 0.45)));
    float2 r = float2(fbm2(c * 2.1 + q * 2.8 + 1.7 + roda(96, 0.35)), fbm2(c * 2.1 + q * 2.8 + 8.3));
    float f = fbm(c * 2.4 + r * 2.4);
    float corpo = exp(-pow((c.y + c.x * 0.35 + (q.x - 0.5) * 0.55) * 1.9, 2));
    float massa = smoothstep(0.27, 0.72, f) * (0.25 + 0.9 * corpo) * lerp(0.5, 1.6, prop[1].x);

    float3 cor = float3(0.006, 0.007, 0.024);
    cor += lerp(gas, outra, smoothstep(0.35, 0.68, r.x)) * massa * massa * 0.85;
    cor += float3(1.0, 0.72, 0.55) * smoothstep(0.52, 0.8, f * 0.6 + q.y * 0.5) * massa * corpo * 0.55; // núcleo quente
    [branch] if (massa > 0.01) {
        float fio = pow(saturate(1 - abs(fbm2(c * 3.3 + r * 3.1 + 20) - 0.44) * 9), 3);
        cor += (gas * 0.5 + 0.35) * fio * massa * 0.3;
    }
    [branch] if (corpo > 0.01) cor *= 1 - 0.7 * smoothstep(0.46, 0.68, fbm2(c * 3.0 + q * 3.5 + 40)) * corpo;

    [loop] for (int i = 0; i < 2 && prop[2].x > 0.5; i++) {
        float lado = i == 0 ? 0.013 : 0.075;
        float2 g = p / lado;
        int2 cel = int2(floor(g));
        float4 s = sorte4(cel + i * 57);
        if (s.z > (i == 0 ? 0.2 : 0.14)) continue;
        float2 d = (frac(g) - 0.25 - 0.5 * s.xy) * lado * tamanho.y;
        float l = length(d);
        float pisca = 0.8 + 0.2 * sin(6.2831853 * (gira(1500 + int(s.x * 5000)) + s.y));
        float3 tom = lerp(float3(0.7, 0.82, 1.0), float3(1.0, 0.88, 0.72), s.x);
        float brilho = i == 0 ? 0.15 + 0.6 * s.w * s.w : 0.6 + 0.4 * s.w;
        float v = smoothstep(i == 0 ? 1.3 : 2.4, 0.2, l);
        if (i == 1) v += exp(-l * 0.35) * 0.3 + (exp(-abs(d.x) * 1.6) * exp(-abs(d.y) * 0.16) + exp(-abs(d.y) * 1.6) * exp(-abs(d.x) * 0.16)) * 0.35 * s.w;
        cor += tom * v * brilho * pisca;
    }
    cor = cor / (1 + cor * 0.25);
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.55 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
