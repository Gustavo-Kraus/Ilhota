// Vagalumes: campina escura, morros, capim na frente e luzes que passeiam e piscam.
// prop[0] = cor da luz, prop[1].x = quantidade, prop[2].x = vento.

// fileira de capim; devolve a cobertura neste ponto
float capim(float2 p, float base, float alt, float passo, int semente) {
    if (p.y < base - alt) return 0;
    if (p.y > base) return 1;
    float cobre = smoothstep(-0.003, 0.003, p.y - (base - alt * 0.12));
    int i0 = int(floor(p.x / passo));
    float brisa = prop[2].x;
    [loop] for (int i = i0 - 4; i <= i0 + 4; i++) {
        float4 s = sorte4(int2(i, semente));
        float h = alt * (0.35 + 0.65 * s.y);
        float u = (base - p.y) / h; // 0 no pé, 1 na ponta
        if (u > 1) continue;
        float balanco = brisa * (0.55 * sin(6.2831853 * (gira(3600) - i * 0.021 + semente * 0.3)) + 0.25 * sin(6.2831853 * (gira(5400 + (i & 7) * 90) + s.w))) * 0.22;
        float x = (i + s.x) * passo + clamp(h * ((s.z - 0.5) * 0.7 + balanco), -3.5 * passo, 3.5 * passo) * u * u;
        float largo = passo * (0.18 + 0.2 * s.w) * (1 - u);
        cobre = max(cobre, smoothstep(0.0012, -0.0012, abs(p.x - x) - largo));
    }
    return cobre;
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float largura = tamanho.x / tamanho.y;
    float3 luz = prop[0].rgb;
    float3 cor = lerp(float3(0.008, 0.014, 0.04), float3(0.03, 0.1, 0.13), smoothstep(0.0, 0.7, p.y));
    float2 lua = float2(largura * 0.74, 0.2);
    float d = length(p - lua);
    cor += float3(0.4, 0.6, 0.65) * (0.16 * exp(-d * 6) + 0.16 * exp(-d * 26));
    [branch] if (d < 0.045) cor = lerp(cor, float3(0.86, 0.92, 0.85) - 0.12 * smoothstep(0.4, 0.75, fbm2(p * 60)), smoothstep(0.042, 0.039, d));
    float2 q = p / 0.022;
    float4 s = sorte4(int2(floor(q)));
    if (s.z < 0.1) cor += smoothstep(1.3, 0.2, length((frac(q) - 0.2 - 0.6 * s.xy) * 0.022) * tamanho.y) * (0.15 + 0.4 * s.w) * smoothstep(0.6, 0.2, p.y);

    // morros com copas de árvores e névoa entre eles
    [branch] if (p.y > 0.55) {
    float longe = 0.66 - 0.16 * (fbm2(float2(p.x * 1.6 + 3, 1)) - 0.45) - 0.018 * ruido(float2(p.x * 38, 2));
    cor = lerp(cor, float3(0.018, 0.062, 0.078), smoothstep(-0.0015, 0.0015, p.y - longe));
    float nevoa = fbm2(float2(p.x * 2.2, p.y * 9) + roda(30, 1.0));
    cor += float3(0.035, 0.09, 0.095) * exp(-pow((p.y - 0.74) * 13, 2)) * nevoa;
    float perto = 0.77 - 0.11 * (fbm2(float2(p.x * 2.3 + 11, 5)) - 0.45) - 0.026 * ruido(float2(p.x * 24, 7)) - 0.008 * ruido(float2(p.x * 90, 3));
    cor = lerp(cor, float3(0.006, 0.026, 0.032), smoothstep(-0.0015, 0.0015, p.y - perto));
    cor += float3(0.03, 0.08, 0.075) * exp(-pow((p.y - 0.9) * 12, 2)) * nevoa; // recorta o capim
    }
    cor = lerp(cor, float3(0.004, 0.018, 0.019), capim(p, 0.99, 0.17, 0.011, 17));

    // vagalumes: um por célula, sem sair dela, para cada ponto olhar só a sua
    float3 atras = 0, frente = 0;
    [loop] for (int i = 0; i < 3 && p.y > 0.2; i++) {
        float lado = 0.13 + 0.05 * i;
        float2 g = p / lado + float2(i * 3.37, i * 1.71);
        int2 cel = int2(floor(g));
        float4 a = sorte4(cel + i * 41);
        float4 b = sorte4(cel + i * 41 + 4096);
        float altura = smoothstep(0.35, 0.8, (cel.y + 0.5 - i * 1.71) * lado); // pela célula, senão o brilho é cortado
        if (a.x > (0.18 + 0.75 * prop[1].x) * altura) continue;
        float2 c = 0.5 + 0.14 * (a.yz - 0.5);
        c.x += 0.13 * sin(6.2831853 * (gira(600 + int(a.z * 900)) + a.w));
        c.y += 0.09 * sin(6.2831853 * (gira(900 + int(a.w * 1100)) + b.x));
        c += 0.04 * float2(sin(6.2831853 * (gira(2400 + int(b.y * 900)) + b.z)), cos(6.2831853 * (gira(2900 + int(b.z * 900)) + b.y)));
        float dist = length(frac(g) - c) * lado;
        float raio = 0.0018 + 0.0017 * i * b.x + 0.0012 * b.x;
        float pisca = smoothstep(-0.45, 0.7, sin(6.2831853 * (gira(2400 + int(b.w * 4000)) + b.y * 7)));
        float fim = smoothstep(0.24 * lado, 0.1 * lado, dist);
        float brilho = pisca * (smoothstep(raio, raio * 0.3, dist) + 0.42 * exp(-dist / (raio * 2.8)) * fim);
        float3 tom = lerp(luz, float3(1, 1, 0.85), smoothstep(raio, 0.0, dist) * 0.7) * brilho;
        if (i == 2) frente += tom; else atras += tom;
    }
    cor += atras;
    cor = lerp(cor, float3(0.0015, 0.007, 0.007), capim(p, 1.03, 0.2, 0.019, 53));
    cor += frente;
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.4 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
