// Chuva no vidro: luzes da cidade desfocadas atrás, gotas paradas e gotas que escorrem.
// prop[0] = cor das luzes, prop[1].x = quanta chuva, prop[2].x = vidro embaçado.

// cidade à noite; `b` é o desfoque (em alturas de tela)
float3 cidade(float2 p, float b) {
    float y = p.y;
    float3 c = lerp(float3(0.012, 0.022, 0.045), float3(0.07, 0.075, 0.11), smoothstep(0.1, 0.75, y));
    c += prop[0].rgb * 0.11 * exp(-pow((y - 0.68) * 4.0, 2));
    [loop] for (int camada = 0; camada < 3; camada++) {
        float lado = 0.17 - 0.045 * camada;
        float2 q = p / lado + float2(camada * 17.3, camada * 5.1);
        q.x += tempo * 0.004 * (camada + 1); // o trânsito, bem devagar
        int2 base = int2(floor(q - 0.5));
        for (int j = 0; j < 4; j++) {
            int2 cel = base + int2(j & 1, j >> 1);
            float4 s = sorte4(cel + camada * 101);
            float altura = (cel.y + s.y - camada * 5.1) * lado;
            float raio = lado * (0.11 + 0.19 * s.z);
            float borda = min(b, lado * 0.45 - raio) + 0.0015;
            float d = length((q - cel - 0.2 - 0.6 * s.xy) * lado);
            if (d > raio + borda) continue; // a maioria das células não toca este ponto
            float4 s2 = sorte4(cel + camada * 977 + 31);
            if (s2.x > 0.12 + 0.75 * exp(-pow((altura - 0.68) * 3.2, 2))) continue;
            float disco = smoothstep(raio + borda, raio - borda, d);
            float3 cor = s2.y < 0.42 ? prop[0].rgb : s2.y < 0.68 ? float3(1.0, 0.62, 0.25) : s2.y < 0.84 ? float3(1.0, 0.2, 0.16) : float3(0.75, 0.86, 1.0);
            float pisca = 0.85 + 0.15 * sin(tempo * (0.4 + s2.z) + s2.w * 40);
            c += cor * disco * (0.22 + 0.55 * s.w * s.w) * pisca * (0.85 + 0.3 * smoothstep(raio * 0.55, raio, d)) * (1 - camada * 0.18);
        }
    }
    return c;
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float chuva = prop[1].x;
    float2 n = 0;      // para onde a gota entorta a luz
    float gota = 0;    // cobertura da gota neste ponto
    float limpo = 0;   // onde o embaçado foi varrido

    // gotas que escorrem, uma coluna por vez
    const float largura = 0.13, periodo = 0.8;
    int col = int(floor(p.x / largura));
    float4 s = sorte4(int2(col, 7));
    float meio = (col + 0.5) * largura;
    // o caminho torto é o mesmo para a gota e para o rastro
    float caminho = meio + sin(p.y * 11 + s.x * 40) * 0.016 + sin(p.y * 29 + s.y * 40) * 0.006;
    float vel = 0.06 + 0.09 * s.z;
    float fase = tempo * vel * 6 + s.w * 40;
    float queda = tempo * vel + 0.8 * sin(fase) / 6 * 1.0 + s.y * periodo; // anda e para
    float v = p.y - queda;
    float k = floor(v / periodo);
    float4 sk = sorte4(int2(col, int(k) + 100));
    if (sk.x < chuva * 1.15) {
        float centro = periodo * (0.72 + 0.2 * sk.y);
        float local = v - k * periodo;
        float acima = centro - local; // > 0: já passou por aqui
        float raio = 0.024 + 0.014 * sk.z;
        float cy = p.y + acima;
        float cx = meio + sin(cy * 11 + s.x * 40) * 0.016 + sin(cy * 29 + s.y * 40) * 0.006;
        float2 d = float2(p.x - cx, -acima);
        d.y *= d.y < 0 ? 0.8 : 1.15; // barriga para baixo
        float l = length(d) / raio;
        if (l < 1) { gota = smoothstep(1.0, 0.82, l); n = d / raio; }
        float comprimento = 0.6 * periodo;
        if (acima > 0 && acima < comprimento) {
            float resto = 1 - acima / comprimento;
            limpo = smoothstep(raio * 0.95, raio * 0.4, abs(p.x - caminho)) * sqrt(resto) * smoothstep(0.0, raio, acima);
            // gotinhas que ficam para trás, presas ao vidro
            float passo = 0.021;
            int i = int(floor(p.y / passo));
            float4 sg = sorte4(int2(col, i + 5000));
            float yg = (i + 0.3 + 0.4 * sg.x) * passo;
            float xg = meio + sin(yg * 11 + s.x * 40) * 0.016 + sin(yg * 29 + s.y * 40) * 0.006 + (sg.y - 0.5) * 0.008;
            float rg = (0.004 + 0.006 * sg.z) * sqrt(resto);
            float2 dg = p - float2(xg, yg);
            float lg = length(dg) / rg;
            if (lg < 1 && gota == 0 && yg < cy - raio) { gota = smoothstep(1.0, 0.7, lg); n = dg / rg; }
        }
    }

    // gotas paradas, em dois tamanhos; aparecem, secam e somem
    for (int c = 0; c < 2; c++) {
        float lado = c == 0 ? 0.075 : 0.036;
        float2 q = p / lado + c * 13.7;
        int2 cel = int2(floor(q));
        float4 a = sorte4(cel + c * 333);
        float4 a2 = sorte4(cel + c * 333 + 4096);
        float vida = frac(tempo * (0.03 + 0.05 * a2.x) + a2.y);
        float raio = (0.11 + 0.19 * a.z * a.z) * smoothstep(0.0, 0.03, vida) * smoothstep(1.0, 0.6, vida);
        if (a2.z < chuva * (c == 0 ? 0.6 : 0.45) && gota == 0 && limpo < 0.6) {
            float2 d = frac(q) - 0.33 - 0.34 * a.xy;
            d.x *= 1 + 0.15 * a.w;
            float l = length(d) / max(raio, 0.001);
            if (l < 1) { gota = smoothstep(1.0, 0.75, l) * smoothstep(0.6, 0.0, limpo); n = d / raio; }
        }
    }

    float embacado = prop[2].x;
    float desfoque = lerp(0.005 + 0.038 * embacado, 0.006, saturate(limpo));
    float3 cor = cidade(p, desfoque);
    cor = lerp(cor, cor * 0.82 + float3(0.035, 0.042, 0.055), embacado * (1 - limpo) * 0.8);
    cor += float3(0.05, 0.065, 0.085) * limpo * (1 - limpo) * 2.0;
    if (gota > 0) {
        // a gota é uma lente: mostra a cena invertida, menor e mais nítida
        float3 dentro = cidade(p - n * 0.11, 0.004) * 1.5 + 0.03;
        float r2 = dot(n, n);
        dentro *= 1 - 0.55 * smoothstep(0.45, 1.0, r2) * smoothstep(0.6, -0.8, n.y);
        dentro += 0.12 * smoothstep(0.35, 1.0, r2) * smoothstep(0.0, 1.0, n.y); // luz juntada embaixo
        dentro += 0.7 * smoothstep(0.3, 0.0, length(n - float2(-0.3, -0.45)));
        cor = lerp(cor, dentro, gota);
    }
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.45 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
