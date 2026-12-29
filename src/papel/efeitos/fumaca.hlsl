// Fumaça: véus de seda colorida que se dobram devagar no escuro.
// prop[0] = primeira cor, prop[1] = segunda cor, prop[2].x = intensidade.

float4 main(float4 pos : SV_Position) : SV_Target {
    float2 c = (pos.xy - 0.5 * tamanho) / tamanho.y;
    float3 cor = float3(0.006, 0.007, 0.014);
    const float a = 6.2831853;
    [loop] for (int i = 0; i < 3; i++) {
        float2 q = c * (1.15 + 0.18 * i) + float2(i * 1.9, i * 0.7);
        q += 0.34 * sin(q.yx * float2(2.1, 1.7) + a * float2(gira(360 + i * 60), -gira(300 + i * 48)) + i);
        q += 0.19 * sin(q.yx * float2(4.3, 3.7) + a * float2(-gira(540 + i * 36), gira(480)) + i * 2.3);
        q += 0.08 * sin(q.yx * float2(8.1, 9.2) + a * float2(gira(720), gira(660 + i * 30)));
        float eixo = q.y - i * 0.7 + (i - 1) * 0.24 - 0.25 * sin(q.x * 1.3 - a * gira(180) + i * 2);
        float largura = 0.09 + 0.08 * sin(q.x * 2.3 + a * gira(240) + i * 4);
        float u = eixo / (abs(largura) + 0.035);
        float veu = exp(-u * u);
        // fios dentro do véu e a dobra brilhante na borda
        float fios = 0.5 + 0.5 * sin(u * 11 + q.x * 5 + i * 3);
        float dobra = exp(-pow((u - 0.85) * 5, 2)) + 0.45 * exp(-pow((u + 0.95) * 7, 2));
        float some = smoothstep(-0.55, 0.5, sin(q.x * 1.9 + i * 2.6 + a * gira(120 + i * 24)));
        float3 tom = lerp(prop[0].rgb, prop[1].rgb, smoothstep(-0.8, 0.8, sin(q.x * 1.6 + q.y + i * 2.1 - a * gira(90))));
        cor += tom * (veu * (0.16 + 0.2 * fios * fios) + dobra * 0.42) * (0.3 + 0.7 * some) * prop[2].x;
        cor += saturate(tom + 0.5) * dobra * dobra * some * 0.14 * prop[2].x;
    }
    cor = 1 - exp(-cor * 1.25);
    float2 u = pos.xy / tamanho - 0.5;
    cor *= 1 - 0.6 * dot(u, u);
    return float4(pontilhar(cor, pos.xy), 1);
}
