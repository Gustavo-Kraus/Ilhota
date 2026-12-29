// Relevo: curvas de nível de um terreno que se transforma devagar.
// prop[0] = cor das linhas, prop[1].x = quantas curvas, prop[2].x = sombreado.

float terreno(float2 p) {
    const float2x2 gir = float2x2(0.8, 0.6, -0.6, 0.8);
    float2 torto = float2(ruido(p * 0.9 + roda(36, 1.2)), ruido(p * 0.9 + 7.7 + roda(48, 1.0)));
    float2 q = p + 0.7 * torto;
    float s = 0.62 * ruido(q + roda(20, 0.9));
    q = mul(gir, q) * 2.1 + 3.7;
    s += 0.27 * ruido(q + roda(30, 0.9));
    q = mul(gir, q) * 2.2 + 9.1;
    return s + 0.11 * ruido(q);
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy / tamanho.y * 2.3;
    float h = terreno(p);
    float passo = 2.3 / tamanho.y;
    // inclinação pela derivada da própria altura: uma só conta do terreno por ponto
    float2 dh = float2(ddx_fine(h), ddy_fine(h));
    float2 grad = dh / passo;
    float n = h * prop[1].x;
    float porPonto = max(length(dh) * prop[1].x, 0.002);
    float d = abs(frac(n + 0.5) - 0.5) / porPonto; // em pontos
    bool mestra = (int(floor(n + 0.5)) % 5) == 0;
    float3 tom = prop[0].rgb;
    float altura = smoothstep(0.2, 0.8, h);

    float3 cor = float3(0.012, 0.017, 0.03);
    float sombreado = prop[2].x;
    float luz = clamp(dot(grad, float2(0.7, 0.7)) * 0.9, -1, 1);
    cor += tom * sombreado * (floor(n) / prop[1].x) * altura * 0.22;
    cor *= 1 + sombreado * luz * 0.45;
    float3 risco = lerp(tom * 0.55 + float3(0.02, 0.03, 0.08), saturate(tom + 0.28), altura);
    // nas selas a inclinação zera: o traço afina junto, senão vira borrão
    float grosso = (mestra ? 1.5 : 0.7) * smoothstep(0.0, 0.018, porPonto);
    float linha = smoothstep(grosso + 0.8, grosso - 0.4, d);
    cor = lerp(cor, risco, linha * (mestra ? 1.0 : 0.6));
    cor += risco * exp(-d / 5.0) * (mestra ? 0.16 : 0.05);
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.55 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
