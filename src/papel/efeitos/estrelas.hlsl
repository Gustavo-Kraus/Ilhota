// Estrelas: campo de estrelas que vem devagar na direção de quem olha, sobre uma faixa de poeira.
// prop[0] = cor da poeira, prop[1].x = quantidade, prop[2].x = brilho.

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y;
    float2 c = (pos.xy - 0.5 * tamanho) / tamanho.y;
    float quanto = prop[1].x, forca = prop[2].x;

    // faixa inclinada de poeira
    float2 r = float2(c.x * 0.9 + c.y * 0.44, c.y * 0.9 - c.x * 0.44);
    float faixa = exp(-pow((r.y + 0.09 * sin(r.x * 2.3 + 1)) * 3.2, 2));
    float3 cor = float3(0.006, 0.009, 0.028);
    [branch] if (faixa > 0.01) {
        float nuvem = fbm2(r * float2(2.2, 4.5) + roda(12, 0.6));
        float fina = fbm2(r * float2(7, 13) + nuvem * 2 + roda(18, 0.5));
        float veio = smoothstep(0.45, 0.72, fbm2(r * float2(5, 14) + 9));
        float3 po = prop[0].rgb * smoothstep(0.18, 0.75, nuvem) * 0.62;
        po += lerp(prop[0].rgb, float3(1.0, 0.72, 0.6), 0.65) * faixa * smoothstep(0.4, 0.75, fina) * 0.34;
        cor += po * faixa * forca * (1 - 0.6 * veio);
    }

    // estrelas paradas, ao longe
    {
        float2 q = p / 0.016;
        int2 cel = int2(floor(q));
        float4 s = sorte4(cel);
        if (s.z < quanto * (0.12 + 0.3 * faixa)) {
            float d = length((frac(q) - 0.25 - 0.5 * s.xy) * 0.016) * tamanho.y;
            float brilho = 0.3 + 0.9 * s.w * s.w * s.w;
            brilho *= 0.8 + 0.2 * sin(6.2831853 * (gira(2000 + int(s.x * 6000)) + s.y));
            cor += brilho * forca * smoothstep(1.3, 0.2, d) * float3(0.8, 0.86, 1.0);
        }
    }

    // camadas que se aproximam: nascem no fundo, crescem e somem antes de saltar
    [loop] for (int i = 0; i < 4; i++) {
        float z = gira(270) + i / 4.0;
        int volta = int(floor(z)) % 270;
        z = frac(z);
        float escala = lerp(16.0, 1.6, z); // células por altura de tela
        float2 q = c * escala + float2(i * 7.3, i * 3.1);
        int2 cel = int2(floor(q));
        float4 s = sorte4(cel + int2(i * 911, volta * 131));
        if (s.z > quanto * 0.45) continue;
        float2 d = (frac(q) - 0.2 - 0.6 * s.xy) / escala * tamanho.y; // em pontos
        float raio = tamanho.y / 1080 * (0.9 + 3.4 * z * z * s.w) + 0.5;
        float l = length(d);
        float some = smoothstep(0.0, 0.35, z) * smoothstep(1.0, 0.82, z);
        float3 tom = lerp(float3(0.65, 0.78, 1.0), float3(1.0, 0.86, 0.68), s.w);
        float halo = exp(-l / (raio * 2.5)) * (0.3 + z) * s.w * 0.45 * smoothstep(0.2 / escala * tamanho.y, 0.0, l);
        cor += tom * some * forca * (smoothstep(raio + 0.8, raio * 0.3, l) * (0.7 + 0.6 * z) + halo);
    }
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.4 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
