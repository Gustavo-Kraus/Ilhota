// Neve: noite de inverno com lua, morros, pinheiros e flocos em várias distâncias.
// prop[0] = cor do céu, prop[1].x = quantidade, prop[2].x = vento.

// fileira de pinheiros sobre um morro; devolve a cobertura neste ponto
float mata(float2 p, float base, float morro, float alt, float passo, float semente) {
    if (p.y < base - morro * 0.55 - alt) return 0; // acima de qualquer ponta
    float chao = base - morro * (fbm(float2(p.x * 1.7 + semente, semente)) - 0.45);
    float cobre = smoothstep(-0.0015, 0.0015, p.y - chao);
    int i0 = int(floor(p.x / passo));
    [loop] for (int i = i0 - 1; i <= i0 + 1; i++) {
        float4 s = sorte4(int2(i, int(semente * 10)));
        float x = (i + 0.2 + 0.6 * s.x) * passo;
        if (s.w > 0.8 || abs(p.x - x) > alt * 0.27) continue;
        float h = alt * (0.45 + 0.55 * s.y);
        float pe = base - morro * (fbm(float2(x * 1.7 + semente, semente)) - 0.45) + 0.006;
        float u = (p.y - (pe - h)) / h; // 0 na ponta, 1 no pé
        if (u < 0 || u > 1) continue;
        float largo = h * 0.26 * u * (0.55 + 0.45 * frac(u * 5.5 + s.z));
        cobre = max(cobre, smoothstep(0.0015, -0.0015, abs(p.x - x) - largo));
    }
    return cobre;
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float largura = tamanho.x / tamanho.y;
    float3 ceu = prop[0].rgb;
    float3 nevoa = ceu * 1.15 + float3(0.16, 0.19, 0.25);
    float3 cor = lerp(ceu * 0.25, ceu, smoothstep(0.0, 0.55, p.y));
    cor = lerp(cor, nevoa, smoothstep(0.4, 0.85, p.y));

    float2 lua = float2(largura * 0.76, 0.2);
    float d = length(p - lua);
    cor += float3(0.55, 0.65, 0.85) * (0.22 * exp(-d * 7) + 0.14 * exp(-d * 24));
    float disco = smoothstep(0.047, 0.044, d);
    [branch] if (disco > 0) cor = lerp(cor, float3(0.90, 0.93, 0.98) - 0.14 * smoothstep(0.4, 0.75, fbm(p * 55)), disco);
    // nuvens finas
    [branch] if (p.y < 0.6) cor += float3(0.05, 0.065, 0.09) * smoothstep(0.45, 0.85, fbm2(float2(p.x * 1.6 - tempo * 0.008, p.y * 5))) * smoothstep(0.6, 0.15, p.y);

    cor = lerp(cor, lerp(nevoa, ceu * 0.6, 0.45), mata(p, 0.74, 0.12, 0.07, 0.028, 2.3));
    cor = lerp(cor, lerp(nevoa, ceu * 0.35, 0.72), mata(p, 0.84, 0.14, 0.13, 0.055, 8.1));
    cor = lerp(cor, ceu * 0.13, mata(p, 0.99, 0.12, 0.30, 0.13, 5.7));
    // neve no chão
    [branch] if (p.y > 0.85) {
    float solo = 0.93 - 0.06 * (fbm(float2(p.x * 2.2, 4.0)) - 0.5);
    float3 branco = lerp(float3(0.55, 0.63, 0.78), ceu * 0.7 + 0.08, smoothstep(solo, 1.02, p.y));
    cor = lerp(cor, branco, smoothstep(-0.002, 0.004, p.y - solo));
    }

    // flocos, do fundo para a frente: os de perto são maiores, mais rápidos e fora de foco
    float quanto = prop[1].x, vento = prop[2].x;
    for (int i = 0; i < 6; i++) {
        float f = i / 5.0;
        float lado = lerp(0.024, 0.2, f * f);
        float vel = lerp(0.025, 0.17, f);
        float2 q = p;
        q.x -= tempo * vento * vel * 0.9 + 0.035 * sin(p.y * 3 + tempo * 0.35 + i);
        q.y -= tempo * vel;
        q = q / lado + i * 19.19;
        int2 cel = int2(floor(q));
        float4 s = sorte4(cel + i * 613);
        float4 s2 = sorte4(cel + i * 613 + 2048);
        if (s2.x > quanto * (i == 5 ? 0.55 : 0.9)) continue;
        float2 c = 0.25 + 0.5 * s.xy;
        c.x += 0.1 * sin(tempo * (0.6 + s.z) + s.w * 6.28);
        float dist = length(frac(q) - c) * lado;
        float raio = lerp(0.0016, 0.012, f * f) * (0.6 + 0.7 * s2.y);
        float borda = (i >= 4 ? raio * (i == 5 ? 0.85 : 0.45) : 0.0) + 1.0 / tamanho.y;
        float floco = smoothstep(raio + borda, raio - borda, dist);
        cor = lerp(cor, float3(0.88, 0.92, 1.0), floco * (i == 5 ? 0.45 : lerp(0.45, 0.9, f)));
    }
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.4 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
