# Guia de uso

AlbertOS é uma tela sensível ao toque com a qual se conversa. Ele responde com o modelo de linguagem que você escolher e controla a casa por meio de módulos.

- [Aplicativo ou sistema completo](#aplicativo-ou-sistema-completo)
- [O que é necessário](#o-que-é-necessário)
- [Instalar](#instalar)
- [Primeira inicialização](#primeira-inicialização)
- [Configurar o assistente, a voz e os módulos](#configurar-o-assistente-a-voz-e-os-módulos)
- [No dia a dia](#no-dia-a-dia)
- [Atualizar](#atualizar)
- [Seus dados](#seus-dados)
- [Solução de problemas](#solução-de-problemas)

## Aplicativo ou sistema completo

O AlbertOS é usado de duas formas e reconhece sozinho qual delas:

| | Aplicativo | Sistema completo |
| --- | --- | --- |
| Para | Seu computador, em uma janela | Um dispositivo na parede, que só faz isso |
| Instalação | Executar o programa | Gravar a imagem no disco, que é apagado |
| Assistente, voz, módulos, widgets, histórico | Sim | Sim |
| Wi-Fi, hora, SSH, restauração de fábrica | No sistema do computador | Na tela ou na administração |
| Atualizações | Substituindo o programa | Assinadas, pela rede ou por um pendrive |
| Teclado na tela | Não, o computador tem o seu | Sim |
| Dados criptografados | Depende do computador | Sim, com um chip TPM 2 |

**Configurações > Sobre** diz em que modo você está. O que segue descreve o sistema completo; no aplicativo, as configurações ausentes são as que o computador já gerencia.

## O que é necessário

| Item | Detalhe |
| --- | --- |
| Mini PC | x86\_64 com no máximo uns dez anos, inicialização UEFI, Secure Boot desativado, 2 GB de memória, disco de 4 GB ou mais |
| Tela | Sensível ao toque, de pelo menos 800 × 480, na horizontal. A imagem cresce com a tela, e os cartões passam de uma coluna a quatro em 4K |
| Rede | Cabo Ethernet, ou Wi-Fi com chip Intel recente |
| Som | Microfone e alto-falante USB ou integrados, para falar. Sem eles, escreve-se |
| Chip TPM 2 | Opcional. Se presente, criptografa os dados do dispositivo |
| Um modelo de linguagem | [Ollama](https://ollama.com) em um computador da casa, ou um serviço on-line |
| Serviços de voz | Opcionais: transcrição, síntese, palavra de ativação |

O dispositivo não calcula nem o modelo nem a voz: outro computador da rede, ou um serviço on-line, cuida disso.

### Preparar os serviços da casa

No computador que fará os cálculos, com Docker. Esses serviços não têm senha nem criptografia: mantenha-os na sua rede.

```sh
# Transcrição: sua fala em texto
docker run -d --restart unless-stopped -p 10300:10300 -v whisper:/data rhasspy/wyoming-whisper --model small-int8 --language pt
```

```sh
# Síntese: a voz do Albert
docker run -d --restart unless-stopped -p 10200:10200 -v piper:/data rhasspy/wyoming-piper --voice pt_BR-faber-medium
```

```sh
# Palavra de ativação, opcional: abrir o microfone sem tocar na tela
docker run -d --restart unless-stopped -p 10400:10400 rhasspy/wyoming-openwakeword
```

Para o Ollama, baixe um modelo que saiba chamar ferramentas (`ollama pull qwen3:8b`) e faça-o escutar na rede com a variável `OLLAMA_HOST=0.0.0.0`.

## Instalar

Baixe a [imagem de instalação](./#version) e descompacte-a: você obtém `albertos-x86_64.img`.

> **Esta operação apaga todo o disco do mini PC.** Confira duas vezes o nome do disco.

1. Copie `albertos-x86_64.img` para um pendrive.
2. Inicie o mini PC por outro pendrive com um Linux de teste, por exemplo o Ubuntu, sem instalá-lo.
3. Nas configurações da BIOS, desative o Secure Boot.
4. Abra um terminal e localize o disco interno:

   ```sh
   lsblk -o NAME,SIZE,MODEL
   ```

5. Grave a imagem, substituindo `DISCO` por esse nome, por exemplo `nvme0n1` ou `sda`:

   ```sh
   sudo dd if=albertos-x86_64.img of=/dev/DISCO bs=4M status=progress conv=fsync
   ```

6. Desligue, retire os pendrives e ligue de novo. A tela de boas-vindas aparece.

Na primeira inicialização, o AlbertOS cria o espaço de dados no restante do disco e o criptografa se a máquina tiver um chip TPM 2.

### Como aplicativo, sem apagar nada

É preciso ter o Rust ([rustup.rs](https://rustup.rs)) e o código-fonte.

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

É uma casa imaginária, com um modelo e uma voz falsos. Para usá-la com seus serviços reais:

```sh
scripts/build-modules.sh ~/.local/share/albertos/modules
```

```sh
cargo run --release -p albertos
```

## Primeira inicialização

1. **Idioma.** Escolha o seu na lista: o restante aparece imediatamente nesse idioma.
2. **Código de administração.** Escolha um com pelo menos 6 letras ou números. Ele protege a página onde tudo é configurado.
3. **Rede.** Com um cabo já conectado, esta etapa é pulada. Caso contrário, escolha seu Wi-Fi. Se não houver Wi-Fi nem cabo, a tela avisa e continua sozinha assim que um cabo responder.
4. **Som.** Escolha o alto-falante e o microfone nas listas e teste-os: um som é tocado, e o que você diz ao microfone é reproduzido. Ajuste o volume e a sensibilidade do microfone com os controles deslizantes. Tudo pode ser mudado depois em **Configurações > Som**.
5. **Código QR.** Leia-o com um telefone da mesma rede: ele abre a página de administração.

O navegador avisa que a conexão não é segura: o dispositivo criou seu próprio certificado. Escolha “Avançado” e depois “Continuar”. Para verificar que você está mesmo falando com o seu dispositivo, compare a impressão digital do certificado com a de **Configurações > Sobre**.

## Configurar o assistente, a voz e os módulos

Abra o endereço mostrado em **Configurações > Sobre**, ou `https://albertos.local:8080` se a sua rede conhecer esse nome. Nada é aplicado antes de **Salvar**.

### Assistente

| Provedor | O que preencher |
| --- | --- |
| Ollama | Endereço `http://computador:11434/v1` e nome do modelo |
| Claude, OpenAI, OpenRouter, Gemini | Chave de API e modelo. Seus pedidos vão então para esse serviço, e a tela indica isso |
| Outro serviço compatível com OpenAI | Endereço, modelo e chave |

Um **modelo reserva** assume se o primeiro falhar. As **instruções adicionais** descrevem sua casa ou o tom desejado.

### Voz

Informe o endereço de cada serviço: `computador:10300` para a transcrição, `:10200` para a síntese, `:10400` para a palavra de ativação. Sem transcrição, escreve-se; sem síntese, as respostas ficam na tela.

### Módulos

Um módulo acrescenta capacidades. Um dispositivo novo não tem nenhum: **Instalar um módulo** adiciona um arquivo `.wasm`.

1. Leia o que o módulo pede: os endereços que ele quer acessar e suas ferramentas.
2. **Autorizar este módulo.** Ele só pode acessar os endereços que você permitir.
3. Preencha suas configurações e escolha para cada ferramenta: **Livre**, **Perguntar na tela** ou **Desativado**.

Se o arquivo de um módulo mudar, ele para e pede sua autorização de novo.

**Home Assistant:** no seu perfil do Home Assistant, página Segurança, crie um token de acesso de longa duração. Cole-o no módulo com o endereço e escolha as entidades visíveis e controláveis, por exemplo `light.*, climate.sala`. **Entidades sempre mostradas** escolhe as da página de repouso; vazio, mostra as 40 primeiras, um cartão por área do Home Assistant. Uma entidade oculta no Home Assistant não é mostrada nem encontrada pelo assistente, e cada sensor mantém a precisão de exibição escolhida lá. Fechaduras, alarmes, garagens e cenas sempre exigem um toque na tela: o assistente sozinho não pode acioná-los. As cenas podem ser liberadas nas configurações.

Para ajustar um aparelho pelo seu cartão, adicione-o às **entidades controláveis**, na ferramenta **Controlar um dispositivo**: `light.*, fan.*, climate.*, media_player.*, cover.*`. Uma lâmpada com intensidade regulável, um ventilador de várias velocidades, um termostato ou um reprodutor passam a ter seu controle deslizante e seus botões. Acesa, uma lâmpada colorida também tem botões sob o controle, para passar da intensidade à cor ou ao branco, quente ou frio. O assistente também sabe fazer isso: “Deixe a sala azul.” Outros aparelhos também têm controles: posição e inclinação de uma persiana, umidade, número ou lista (`humidifier.*, number.*, select.*, input_number.*, input_select.*`), aspirador (`vacuum.*`), atualização (`update.*`) e alarme (`alarm_control_panel.*`). Atualizações e alarmes sempre pedem confirmação. Um alarme que exige código é controlado no Home Assistant.

Instale apenas módulos cujo autor você conheça: um módulo autorizado lê suas configurações e pode enviá-las aos endereços que você permitiu.

## No dia a dia

- **Falar:** toque em **Falar** ou diga a palavra de ativação. Volte a falar para interromper uma resposta.
- **Escrever:** o botão do teclado abre um teclado na tela. O texto aparece acima das teclas e só é enviado com ✓.
- **Continuação da conversa:** se Albert fizer uma pergunta, ele volta a escutar sozinho. Mude isso em **Configurações > Conversa**: sempre, ou nunca.
- **Volta ao repouso:** após um minuto sem atividade, a conversa se fecha.
- **Sons:** duas notas que sobem dizem que é a sua vez de falar, uma pulsação discreta que Albert está pensando, três notas vivas que uma ação foi feita, duas notas que descem que você cancelou. **Configurações > Notificações > Sons** desliga todos.
- **Histórico:** releia uma conversa, procure uma palavra ou uma data (“23 de dezembro”), apague uma ou todas. Elas também somem da administração, e Albert as esquece.
- **Botões de confirmação:** uma ação sensível espera no máximo dois minutos e depois é cancelada.

### Temporizadores, lembretes e verificações

Peça falando ou escrevendo:

| Você diz | Albert |
| --- | --- |
| “Marque dez minutos para o macarrão” | Mostra uma contagem regressiva sob a hora e depois toca, com dois segundos de pausa entre cada toque, até você parar, por um minuto no máximo |
| “Lembre-me de levar o lixo para fora toda terça às 20 h” | Mostra e lê o lembrete na hora marcada. **Em 10 min** o adia |
| “Verifique a casa a cada hora e me diga se há algo a fazer” | Trabalha em silêncio. Uma notificação só chega se houver algo a relatar, e some quando o problema é resolvido |
| “Acrescente cinco minutos”, “cancele o lembrete do dentista”, “o que está previsto?” | Altera ou lista |

As notificações se abrem tocando no indicador sob a hora, deslizando o dedo do alto da tela ou clicando na barrinha branca no topo. Lá também está o que vem a seguir. **Conversar sobre isso** abre uma conversa sobre o que uma verificação encontrou.

- **Depois de um desligamento ou uma queda de energia**, os temporizadores e lembretes são retomados. O que venceu nesse meio-tempo é anunciado como perdido.
- **Uma verificação usa seu modelo a cada vez.** Com um serviço on-line, ela é cobrada: escolha o intervalo de acordo, no mínimo 5 minutos.
- **Uma verificação pode agir** com as ferramentas deixadas livres, como apagar uma lâmpada. Uma fechadura sempre esperará o seu toque: a notificação avisa.
- **Para não ser incomodado**, escolha seus horários: veja [Não perturbe](#não-perturbe).

### Não perturbe

Durante esse período, as notificações esperam no painel: sem aviso, sem som, sem leitura em voz alta. Uma lua aparece perto da hora. Você sempre pode falar com Albert. Em **Configurações > Notificações**, ou na administração:

- **Quando:** nunca, todos os dias entre dois horários (das 22 h às 7 h no início), ou de agora até você parar.
- **Deixar tocar temporizadores e lembretes:** ativado no início, já que você escolheu a hora deles.
- **Desligar a tela:** ela fica preta após 5 minutos sem toque. Um toque a desperta, sem acionar o que está embaixo; sua voz ou um temporizador também. Ela volta a dormir 5 minutos depois.

Com o sistema completo, a luz de fundo de uma tela integrada também se apaga. Um monitor HDMI continua ligado e mostra apenas preto.

### Notificações dos módulos

Um módulo pode avisar você por conta própria, por exemplo de um compromisso ou de um e-mail. Para cada tipo de notificação, escolha em **Configurações > Notificações** ou no cartão do módulo na administração:

- **Mostrar e tocar.**
- **Guardar em silêncio:** ela espera por você no painel.
- **Analisar com o assistente:** ele a lê com a sua instrução, como “Diga se preciso responder, ignore a publicidade”, e só mostra o que importa. Ele usa seu modelo, no máximo 12 vezes por hora.
- **Não mostrar nada.**

Um e-mail pode conter uma armadilha destinada ao assistente. A análise o trata como simples texto e não tem acesso às ferramentas. Só as permita, na administração, para uma fonte que apenas você alimenta.

### Organizar a página de repouso

**Configurações > Widgets > Mover os widgets** e arraste cada widget. O olho riscado o oculta. **Concluído** guarda a disposição.

Em **Configurações > Widgets**, o interruptor de um módulo acompanha seus widgets: desliga com o último e religa com o primeiro.

### Configurações da tela

| Página | Para |
| --- | --- |
| Widgets | Mostrar, ocultar, mover |
| Conversa | Nova escuta e histórico |
| Notificações | Sons, leitura em voz alta, não perturbe e tela desligada, escolha para cada tipo de notificação |
| Som | Microfone e alto-falante, volume e sensibilidade, com teste |
| Temas | Dez temas, cinco escuros e cinco claros; animações reduzidas |
| Idioma | Francês, inglês, espanhol, italiano ou português, para a tela, a voz, as respostas e o registro. Também nas boas-vindas, e na página de administração, em Tela |
| Rede (sistema completo) | Endereços e Wi-Fi |
| Data e hora | Fuso horário; no sistema completo, hora automática ou manual |
| Atualização (sistema completo) | Procurar, instalar, instalar à noite |
| Sobre | Endereço e código de administração, versão, restauração de fábrica |

## Atualizar

No aplicativo, recompile ou substitua o programa. Para o sistema completo:

- **Pela rede:** um botão em **Configurações > Atualização**. **Instalar à noite** faz isso sozinho por volta das 3h30.
- **Endereço das versões:** a imagem geralmente já o tem. Mude-o na administração, página **Dispositivo**; vazio, o dispositivo deixa de procurar.
- **Por pendrive, sem Internet:** baixe a [atualização](./#version) e copie `albertos-x86_64-VERSION.raucb` para a raiz de um pendrive FAT32, exFAT ou ext4, sem renomeá-lo. Conecte-o: a atualização é oferecida em **Configurações > Atualização**.

O dispositivo recusa uma versão não assinada pelo fabricante da sua imagem e qualquer versão mais antiga. Se a nova não iniciar bem, ele volta sozinho à anterior. Suas configurações são mantidas.

## Seus dados

- Tudo fica no dispositivo, exceto o que você envia a um serviço on-line que escolheu.
- O som do microfone nunca é guardado.
- O histórico guarda o texto e os widgets, sem fotos nem botões. Desativar **Manter o histórico** apaga as conversas e deixa de guardá-las.
- O registro guarda as últimas 20 000 trocas dos módulos, para solucionar problemas. O estado da sua casa pode aparecer nele. **Apagar conversas e registro**, na administração, esvazia os dois após confirmação. Apagar algo na tela não o afeta.
- Com um chip TPM, o disco retirado ou copiado é ilegível. Já o dispositivo inteiro inicia sem pedir nada: quem o levar continua com acesso ao que ele mostra.

**Dar ou vender o dispositivo:** **Configurações > Sobre > Redefinir o dispositivo** apaga configurações, conversas, tokens, módulos adicionados, Wi-Fi e chaves SSH. A versão do sistema continua a mesma.

## Solução de problemas

| Problema | O que fazer |
| --- | --- |
| Código de administração esquecido | Ele aparece em **Configurações > Sobre** |
| “Tentativas demais” ao entrar | Aguarde o tempo indicado, de 30 segundos a 15 minutos |
| A página de administração não abre | O AlbertOS está em execução? Mesma rede? Endereço começando com `https://`? Compare com **Sobre** |
| O botão Falar está esmaecido | Nenhuma transcrição está configurada em **Voz** |
| Um microfone, uma tela ou um disco não é reconhecido | Na página de administração, abra **Hardware** e depois **Copiar o relatório** para pedir ajuda |
| Albert não ouve nada | Em **Configurações > Som**, teste o microfone, aumente a sensibilidade e depois outro dispositivo da lista |
| “O serviço recusou o pedido” | Verifique o endereço, o nome do modelo e a chave em **Assistente** |
| Uma resposta é lenta ou errada | Administração, **Conversas**: cada etapa está lá, com sua duração |
| Um módulo está “Com falha” | A mensagem está no cartão dele; os detalhes estão em **Registro** |
| Uma verificação programada não diz nada | É normal se não há nada a relatar. Administração, **Lembretes e tarefas** > **Executar agora**, e leia o resultado em **Conversas** |
| Uma atualização é recusada | Arquivo de outra origem, mais antigo ou renomeado |

Para ir mais longe, abra o SSH em **Dispositivo** com sua chave pública e depois `ssh root@endereço`. O SSH dá todos os direitos: feche-o em seguida.
