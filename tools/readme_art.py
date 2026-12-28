from PIL import Image, ImageDraw, ImageFont
import os, random
# Draws the README graphics. Run from anywhere.
R=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','')
BG,PANEL,TEXT,DIM,ART,INK,RED=(16,16,16),(23,23,23),(228,224,216),(152,149,142),(120,118,112),(18,18,18),(217,69,47)
LINE=(46,45,44)
font=lambda name,s:ImageFont.truetype(R+f'assets/{name}',s)
F=lambda s:font('JetBrainsMono-Bold.ttf',s)
S=lambda s:font('PlayfairDisplay-Black.ttf',s)
K=lambda s:font('MiniKana.otf',s)

def canvas(w,h,colour=BG):
    im=Image.new('RGB',(w,h),colour)
    rnd=random.Random(w*h)
    px=im.load()
    for y in range(h):
        for x in range(w):
            k=rnd.randrange(-3,4)
            px[x,y]=tuple(max(0,c+k) for c in px[x,y])
    return im,ImageDraw.Draw(im)

def frame(d,x0,y0,x1,y1,n=14):
    d.rectangle([x0,y0,x1,y1],outline=LINE)
    for x,y,sx,sy in ((x0,y0,1,1),(x1,y1,-1,-1)):
        d.line([x,y,x+n*sx,y],fill=DIM,width=2)
        d.line([x,y,x,y+n*sy],fill=DIM,width=2)

def art(im,name,box,colour=ART):
    src=Image.open(R+f'assets/art/{name}.png').convert('RGBA')
    src.thumbnail((box[2],box[3]),Image.LANCZOS)
    im.paste(Image.new('RGB',src.size,colour),(box[0]+(box[2]-src.width)//2,box[1]+box[3]-src.height),src.getchannel('A'))

def barcode(d,x,y,h=18):
    for i,w in enumerate((2,1,3,1,1,2,1,3,2,1,1,3,1,2,2,1,3,1,1,2,3,1,2,1)):
        d.rectangle([x+i*6,y,x+i*6+w-1,y+h],fill=DIM)

# Banner
im,d=canvas(1200,360)
d.text((-10,-40),'AGENT',font=S(270),fill=(23,23,23))
d.text((840,30),'猫',font=K(300),fill=(30,30,29))
frame(d,16,16,1183,343,24)
d.text((60,92),'守',font=K(18),fill=DIM); d.text((86,93),'AGENT DOSSIER',font=F(15),fill=DIM)
d.text((56,110),'MiniAgent',font=S(104),fill=TEXT)
d.text((62,240),'// A coding agent hub for Windows and Arch Linux',font=F(21),fill=DIM)
barcode(d,62,292)
art(im,'stand',(830,24,330,320))
im.save(R+'docs/banner.png',optimize=True)

def header(name,n,title,sub):
    im,d=canvas(1200,76)
    d.text((8,40),n,font=F(20),fill=ART,anchor='lm')
    d.text((56,40),title,font=S(34),fill=TEXT,anchor='lm')
    x=56+d.textlength(title,font=S(34))+24
    d.text((x,42),sub.upper(),font=F(15),fill=DIM,anchor='lm')
    d.line([x+d.textlength(sub.upper(),font=F(15))+24,40,1192,40],fill=LINE,width=2)
    im.save(R+f'docs/h-{name}.png',optimize=True)
for n,(name,title,sub) in enumerate((('start','Get started','windows or arch'),('use','Using it','chat and agents'),
        ('features','Features','what it does'),('more','Good to know','safety and building')),1):
    header(name,f'{n:02}',title,sub)

def button(name,top,sub,primary):
    im,d=canvas(520,120,TEXT if primary else PANEL)
    if not primary: frame(d,0,0,519,119)
    fg=INK if primary else TEXT
    d.text((260,47),top,font=F(30),fill=fg,anchor='mm')
    d.text((260,86),sub,font=F(18),fill=INK if primary else DIM,anchor='mm')
    im.save(R+f'docs/btn-{name}.png',optimize=True)
button('windows','// WINDOWS','Download the installer',True)
button('arch','// ARCH LINUX','Download the package',False)
