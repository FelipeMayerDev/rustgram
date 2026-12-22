# Rustgram — Opções de Ícone e Análise Comparativa

## 1. Ferramenta e Modelo Utilizados
- **Ferramenta nativa do Antigravity (`agy`)**: subagente nativo `image-generator` invocando a ferramenta `generate_image` (`AspectRatio: "1:1"`).
- **Modelo de imagem efetivamente utilizado**: **Nano Banana** — ID do modelo no servidor confirmado como `gemini-nano-banana-3` (o schema nativo de `generate_image` não expõe seletor manual entre variantes Nano Banana / Nano Banana Pro e roteia automaticamente para `gemini-nano-banana-3`).
- **Pós-processamento**: extração de transparência externa RGBA em `1024×1024 px` com descontaminação subpixel de halo branco nas bordas (garantindo recorte limpo em temas claros e escuros, preservando os elementos brancos internos como o avião da carapaça na Opção 1, brilhos na Opção 3 e marca fundida na Opção 5).

## 2. Arquivos Entregues (`design/rustgram-icons/`)
1. `option-1-negative-space-crab.png` (`1024×1024`, RGBA transparente) — Caranguejo laranja estilizado visto de topo com avião de papel branco recortado no espaço negativo da carapaça.
2. `option-2-origami-pincer-plane.png` (`1024×1024`, RGBA transparente) — Avião azul Telegram em dobras de origami com pinças dobradas laranja integradas nas laterais e contorno escuro limpo.
3. `option-3-mascot-launching-plane.png` (`1024×1024`, RGBA transparente) — Mascote caranguejo simpático lançando/segurando um avião de papel azul e branco em voo.
4. `option-4-geometric-claw-wings.png` (`1024×1024`, RGBA transparente) — Símbolo geométrico minimalista onde duas garras formam a base/asas de um avião delta com gradiente suave laranja-azul.
5. `option-5-circular-fused-seal.png` (`1024×1024`, RGBA transparente) — Selo circular azul com aro contrastante e emblema central fundindo caranguejo e avião de papel em branco e laranja.
6. `prancha-comparativa.png` (`1876×1260`, PNG) — Prancha comparativa numerada de 1 a 5 exibindo cada ícone sobre fundo escuro, fundo claro, grade alpha de transparência, **miniaturas reais 1:1 a `32×32 px`** (claro e escuro) e inspeção ampliada `3×` da renderização a `32 px`.

## 3. Avaliação de Legibilidade (Claro, Escuro e Miniatura 32×32 px)
- **Opção 1 (`option-1-negative-space-crab.png`)**: Excelente contraste tanto no escuro quanto no claro; como o avião interno é branco opaco envolto pela carapaça laranja ampla, mesmo a `32×32 px` lê-se imediatamente tanto a silhueta do caranguejo quanto a seta diagonal do avião no centro.
- **Opção 2 (`option-2-origami-pincer-plane.png`)**: Ótima leitura a `32×32 px` graças ao contorno azul-marinho contínuo e à separação cromática forte entre o corpo azul do avião e as duas pinças laranja salientes.
- **Opção 3 (`option-3-mascot-launching-plane.png`)**: Muito carismática em tamanhos médios/grandes (`128 px+`, splash, README), porém a `32×32 px` a divisão da área útil entre o corpo do mascote e o avião acima reduz a escala relativa de cada elemento e comprime as expressões faciais.
- **Opção 4 (`option-4-geometric-claw-wings.png`)**: Silhueta externa mais moderna, limpa e aerodinâmica; mantém leitura nítida a `32×32 px` tanto no claro quanto no escuro, com transição cromática direta entre o laranja Rust (garras) e o azul Telegram (bico do avião).
- **Opção 5 (`option-5-circular-fused-seal.png`)**: Formato de medalhão circular clássico de mensageiro (pronto para docks com ícones redondos como o Telegram oficial); a `32×32 px` o avião branco/laranja domina bem o selo azul, embora as pernas laterais fiquem discretas nessa escala.

## 4. Recomendação Final
- **Recomendação principal para ícone de aplicativo (bandeja 16–32 px, dock e launcher)**: **Opção 4 (`option-4-geometric-claw-wings.png`)** ou **Opção 1 (`option-1-negative-space-crab.png`)**.
  - Escolha a **Opção 4** se desejar uma **marca tecnológica moderna e minimalista**: possui o menor número de microdetalhes, síntese geométrica direta garras→asas + gradiente Rust→Telegram e excelente nitidez a `32 px`.
  - Escolha a **Opção 1** se preferir **reconhecimento instantâneo dos dois símbolos clássicos** (silhueta icônica do caranguejo Rust + avião branco do Telegram cravado no centro com máximo contraste).
  - Como alternativa para ecossistemas que padronizam ícones circulares (como clientes Telegram desktop/Linux), a **Opção 5** oferece o encaixe mais próximo da linguagem visual tradicional do Telegram.
