// Aurora: cortinas de luz sobre um céu estrelado, com montanhas e um lago.
// prop[0] = cor de baixo, prop[1] = cor do alto, prop[2].x = intensidade, prop[3].x = estrelas.

float3 cortinas(float x, float y) {
    float3 soma = 0;
    [loop] for (int i = 0; i < 3; i++) {
        float t = tempo * (0.022 + 0.008 * i);
        float u = x * (1.0 + 0.35 * i) + i * 4.7;
        // a barra de baixo ondula em grande escala e dobra em pequena
        float base = 0.32 + 0.16 * i + 0.30 * (fbm2(float2(u * 0.9 - t, i * 9.0 + t * 0.6)) - 0.5) + 0.05 * sin(u * 3.1 + t * 5 + i * 2);
        float d = base - y; // > 0: acima da barra
        if (d < -0.05) continue; // abaixo da barra não há luz
        float torto = u + 0.12 * fbm2(float2(u * 2.2 + t, y * 1.6 - t));
        float raios = ruido(float2(torto * 26 + t * 3, t * 4)) * 0.6 + ruido(float2(torto * 71 - t * 7, t * 6 + 5)) * 0.4;
        float manchas = smoothstep(0.25, 0.75, fbm2(float2(u * 1.3 + t * 1.7, i * 3.0 - t)));
        float alcance = 0.09 + 0.22 * ruido(float2(torto * 7 - t * 2, i * 5.0 + t));
        float forma = smoothstep(-0.012, 0.018, d) * exp(-max(d, 0) / alcance);
        float fio = exp(-abs(d - 0.012) * 90) * 0.45;
        float forca = (forma * (0.25 + 1.1 * raios * raios) + fio) * (0.25 + 0.75 * manchas) * (1.0 - 0.22 * i);
        soma += lerp(prop[0].rgb, prop[1].rgb, smoothstep(0.02, 0.22, d)) * forca;
    }
    return soma * prop[2].x * 0.85;
}

float3 estrelas(float2 p) {
    float3 soma = 0;
    for (int i = 0; i < 2; i++) {
        float lado = i == 0 ? 0.014 : 0.045;
        float2 q = p / lado;
        int2 cel = int2(floor(q));
        float4 s = sorte4(cel + i * 71);
        if (s.z > (i == 0 ? 0.22 : 0.16)) continue;
        float d = length((frac(q) - 0.2 - 0.6 * s.xy) * lado) * tamanho.y; // em pontos
        float brilho = (i == 0 ? 0.55 : 1.0) * (0.3 + 0.7 * s.w * s.w);
        brilho *= 0.75 + 0.25 * sin(tempo * (0.6 + 2.5 * s.x) + s.y * 50);
        float raio = tamanho.y / 1080 * (i == 0 ? 0.9 : 1.6) + 0.25;
        soma += lerp(float3(0.75, 0.83, 1.0), float3(1.0, 0.9, 0.78), s.x) * brilho * smoothstep(raio + 0.8, raio * 0.2, d);
    }
    return soma;
}

float3 ceu(float2 p) {
    float3 c = lerp(float3(0.004, 0.008, 0.028), float3(0.02, 0.055, 0.085), smoothstep(0.0, 0.85, p.y));
    float3 a = cortinas(p.x, p.y);
    // clarão no horizonte: recorta as montanhas
    c += lerp(prop[0].rgb, float3(0.1, 0.25, 0.5), 0.6) * 0.2 * prop[2].x * exp(-pow((p.y - 0.78) * 6.5, 2));
    if (prop[3].x > 0.5) c += estrelas(p) * (1 - saturate(dot(a, 0.6)));
    return c + a;
}

float crista(float x, float base, float altura, float escala, float semente) {
    return base - altura * (fbm(float2(x * escala + semente, semente)) - 0.3) - altura * 0.12 * ruido(float2(x * escala * 14, semente + 3));
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    const float margem = 0.855;
    bool agua = p.y > margem;
    float2 q = p;
    if (agua) {
        q.y = 2 * margem - p.y;
        float onda = ruido(float2(p.x * 9 + tempo * 0.15, p.y * 160 - tempo * 0.9)) - 0.5;
        q.x += onda * 0.02;
        q.y -= (p.y - margem) * 1.6 + onda * 0.012;
    }
    float3 cor = ceu(q);
    [branch] if (q.y > 0.55) { // o resto é só céu
    float longe = crista(q.x, 0.77, 0.26, 2.1, 11);
    float perto = crista(q.x, 0.86, 0.11, 3.4, 27);
    float3 brilho = lerp(prop[0].rgb, prop[1].rgb, 0.3) * prop[2].x;
    // neve nos cumes, pegando a luz da aurora
    if (q.y > longe) {
        float cume = smoothstep(0.003, -0.003, q.y - longe - 0.05 * pow(fbm(q * float2(55, 16)), 2)) * smoothstep(0.73, 0.66, longe);
        cor = float3(0.008, 0.022, 0.038) + brilho * 0.05 * smoothstep(longe + 0.1, longe, q.y) + (brilho * 0.16 + float3(0.03, 0.05, 0.08)) * cume;
    }
    // pinheiros na encosta da frente
    float cel = floor(q.x / 0.014);
    float4 s = sorte4(int2(int(cel), 3));
    float alt = 0.012 + 0.03 * s.x * smoothstep(0.35, 0.7, ruido(float2(q.x * 5, 1)));
    float dx = abs(q.x - (cel + 0.5) * 0.014) / 0.0075;
    float topo = perto - alt * saturate(1 - dx) - 0.004 * step(0.5, frac((q.y - perto) / 0.006)) * step(dx, 0.8);
    if (q.y > topo) cor = float3(0.002, 0.006, 0.010);
    }
    if (agua) cor = cor * 0.7 + float3(0.001, 0.007, 0.014);
    return float4(pontilhar(cor, pos.xy), 1);
}
