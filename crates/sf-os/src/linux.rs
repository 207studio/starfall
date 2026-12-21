pub use crate::desktop::Desktop as LinuxBackend;

pub(super) fn command() -> std::process::Command {
    let mut cmd = std::process::Command::new("python3");
    cmd.args(["-I", "-c", BRIDGE]).env("GDK_SCALE", "1");
    cmd
}

const BRIDGE: &str = r#"
import json, os, re, shutil, subprocess, sys
from collections import deque
import gi
gi.require_version('Gdk','3.0')
from gi.repository import Gdk, Gio, GLib
request=json.load(sys.stdin)
op=request['op']
wayland=bool(os.getenv('WAYLAND_DISPLAY'))
def emit(value):
    print(json.dumps(value))
    sys.exit(0)

def atspi():
    gi.require_version('Atspi','2.0')
    from gi.repository import Atspi
    Atspi.init()
    return Atspi

def children(element,limit):
    for i in range(min(limit,element.get_child_count())):
        child=element.get_child_at_index(i)
        if child is not None:
            yield child

def apps():
    desktop=atspi().get_desktop(0)
    yield from children(desktop,desktop.get_child_count())

def bounds(element):
    box=element.get_extents(atspi().CoordType.SCREEN)
    return dict(x=box.x,y=box.y,w=max(0,box.width),h=max(0,box.height))

def window(pid,owner,title,box,active):
    return dict(pid=pid,owner_name=owner,title=title,bounds=box,layer=0,is_target=active,is_own=False)

def windows():
    result=[]
    if wayland:
        A=atspi()
        for app in apps():
            for win in children(app,app.get_child_count()):
                state=win.get_state_set()
                if state.contains(A.StateType.SHOWING):
                    result.append(window(app.get_process_id(),app.get_name() or '',win.get_name() or '',bounds(win),state.contains(A.StateType.ACTIVE)))
        return sorted(result,key=lambda w:not w['is_target'])
    from Xlib import display,X
    server=display.Display()
    root=server.screen().root
    def prop(win,name,default):
        value=win.get_full_property(server.intern_atom(name),X.AnyPropertyType)
        return value.value if value is not None else default
    active=prop(root,'_NET_ACTIVE_WINDOW',[0])[0]
    ids=prop(root,'_NET_CLIENT_LIST_STACKING',None)
    if ids is None:
        raise RuntimeError('EWMH stacking unavailable')
    for wid in reversed(ids):
        win=server.create_resource_object('window',wid)
        if win.get_attributes().map_state!=X.IsViewable:
            continue
        pid=int(prop(win,'_NET_WM_PID',[0])[0])
        cls=win.get_wm_class()
        owner=cls[-1] if cls else ''
        title=prop(win,'_NET_WM_NAME',b'').decode('utf-8','replace') or win.get_wm_name() or ''
        pos=root.translate_coords(win,0,0)
        geo=win.get_geometry()
        left,right,top,bottom=prop(win,'_NET_FRAME_EXTENTS',[0,0,0,0])
        box=dict(x=pos.x-left,y=pos.y-top,w=geo.width+left+right,h=geo.height+top+bottom)
        result.append(window(pid,owner,title,box,wid==active))
    return result

def monitors():
    display=Gdk.Display.get_default()
    for index in range(display.get_n_monitors()):
        m=display.get_monitor(index)
        g=m.get_geometry()
        yield dict(id=index,width_px=g.width,height_px=g.height,width_pt=g.width,height_pt=g.height,origin_x=g.x,origin_y=g.y,scale_factor=1)

def tree():
    A=atspi()
    app=next(a for a in apps() if a.get_process_id()==request['pid'])
    root=next((w for w in children(app,app.get_child_count()) if w.get_name()==request['title']),app)
    queue=deque([root])
    roles={'frame':'window','dialog':'dialog','push button':'button','button':'button','entry':'text_field',
           'password text':'text_field','text':'text_area','link':'link','menu item':'menu_item','page tab':'tab',
           'check box':'check_box','radio button':'radio_button','combo box':'combo_box','list':'list','list box':'list',
           'list item':'list_item','label':'static_text','image':'image','panel':'group','scroll pane':'scroll_area','tool bar':'toolbar'}
    nodes=[]
    while queue and len(nodes)<request['limit']:
        element=queue.popleft()
        role=element.get_role_name()
        secure=element.get_role()==A.Role.PASSWORD_TEXT or role=='password text'
        state=element.get_state_set()
        interfaces=element.get_interfaces()
        box=bounds(element) if 'Component' in interfaces else dict(x=0,y=0,w=0,h=0)
        value=None
        if not secure and 'Text' in interfaces:
            value=element.get_text(0,min(4096,element.get_character_count()))
        actions=[element.get_action_name(i) for i in range(element.get_n_actions())] if 'Action' in interfaces else []
        node=dict(ref_id='@e'+str(len(nodes)+1),role=roles.get(role,'unknown'),name=element.get_name() or '',
                  value=value,bounds=box,secure=secure,actions=actions,enabled=state.contains(A.StateType.ENABLED),
                  focused=state.contains(A.StateType.FOCUSED),children_count=max(0,element.get_child_count()))
        nodes.append(node)
        if not secure:
            queue.extend(children(element,request['limit']-len(nodes)-len(queue)))
    if op=='tree':
        emit(nodes)
    expected=request['node']
    if not node['enabled'] or any(node[k]!=expected[k] for k in ('ref_id','role','name','secure','bounds')):
        raise RuntimeError('stale reference')
    action=request['action']
    kind=action['op']
    if kind=='focus_ref':
        success=element.grab_focus()
    elif kind=='type_ref':
        success=element.set_text_contents(action['text'])
    elif kind=='click_ref' and action['button']=='left' and action['count']==1:
        index=next(i for i,a in enumerate(actions) if a.lower() in ('press','click','activate','toggle'))
        success=element.do_action(index)
    else:
        raise RuntimeError('unsupported semantic action')
    if not success:
        raise RuntimeError('AT-SPI rejected action')
    emit('AT-SPI2')

def portal():
    bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
    desktop='org.freedesktop.portal.Desktop'
    token='sf'+os.urandom(12).hex()
    sender=bus.get_unique_name()[1:].replace('.','_')
    path='/org/freedesktop/portal/desktop/request/'+sender+'/'+token
    loop=GLib.MainLoop()
    result=[]
    def response(bus,sender,path,interface,signal,params):
        code,values=params.unpack()
        if code==0:
            result.append(values['uri'])
        loop.quit()
    subscription=bus.signal_subscribe(desktop,'org.freedesktop.portal.Request','Response',path,None,Gio.DBusSignalFlags.NONE,response)
    opts={'handle_token':GLib.Variant('s',token),'interactive':GLib.Variant('b',False)}
    bus.call_sync(desktop,'/org/freedesktop/portal/desktop','org.freedesktop.portal.Screenshot','Screenshot',
                  GLib.Variant('(sa{sv})',('',opts)),None,Gio.DBusCallFlags.NONE,30000,None)
    GLib.timeout_add_seconds(60,loop.quit)
    loop.run()
    bus.signal_unsubscribe(subscription)
    if not result:
        raise RuntimeError('portal declined capture')
    from PIL import Image
    image=Image.open(Gio.File.new_for_uri(result[0]).get_path())
    screens=list(monitors())
    x=min(m['origin_x'] for m in screens)
    y=min(m['origin_y'] for m in screens)
    w=max(m['origin_x']+m['width_px'] for m in screens)-x
    h=max(m['origin_y']+m['height_px'] for m in screens)-y
    if image.size!=(w,h):
        raise RuntimeError('portal geometry differs from logical screen')
    return image,x,y

def screenshot():
    from PIL import ImageGrab
    d=request['display']
    x,y=d['origin_x'],d['origin_y']
    w,h=d['width_px'],d['height_px']
    if wayland:
        image,left,top=portal()
        x,y=x-left,y-top
        image=image.crop((x,y,x+w,y+h))
    else:
        image=ImageGrab.grab(bbox=(x,y,x+w,y+h),xdisplay=os.environ['DISPLAY'])
    sys.stdout.buffer.write(image.convert('RGBA').tobytes('raw','BGRA'))

def drive():
    if wayland:
        raise RuntimeError('global input requires X11 window stacking')
    action=request['action']
    kind=action['op']
    p=request.get('point')
    args=[]
    def move(x,y):
        args.extend(['mousemove',str(x),str(y)])
    def key(name):
        aliases={'ctrl':'Control_L','control':'Control_L','shift':'Shift_L','alt':'Alt_L','meta':'Super_L','enter':'Return','esc':'Escape','backspace':'BackSpace','left':'Left','right':'Right','up':'Up','down':'Down','tab':'Tab','delete':'Delete'}
        if not re.fullmatch('[A-Za-z0-9_]+',name):
            raise ValueError('invalid key')
        return aliases.get(name.lower(),name)
    button={'left':'1','middle':'2','right':'3'}[action.get('button','left')]
    if kind=='drag':
        move(action['x1'],action['y1'])
        args+=['mousedown','1']
        move(action['x2'],action['y2'])
        args+=['mouseup','1']
    elif p and kind!='hold_mouse':
        move(p['x'],p['y'])
    if kind in ('click','click_ref','double_click','focus_ref','type_ref'):
        args+=['click','--repeat',str(action.get('count',2 if kind=='double_click' else 1)),button]
    if kind=='scroll':
        for field,positive,negative in [('dy','4','5'),('dx','7','6')]:
            delta=action[field]
            if delta:
                args+=['click','--repeat',str(abs(delta)),positive if delta>0 else negative]
    if kind in ('hold_mouse','release_mouse'):
        args+=['mousedown' if kind=='hold_mouse' else 'mouseup',button]
    if kind=='press':
        args+=['key','+'.join(key(k) for k in action['keys'])]
    if kind in ('hold','release'):
        args+=['keydown' if kind=='hold' else 'keyup',key(action['key'])]
    if args:
        subprocess.run(['xdotool',*args],check=True,stdout=subprocess.DEVNULL)
    if kind in ('type','type_ref'):
        subprocess.run(['xdotool','type','--file','-'],input=action['text'].encode(),check=True,stdout=subprocess.DEVNULL)
    emit('xdotool')

if op=='permissions':
    try:
        ready=atspi().get_desktop(0) is not None
    except Exception:
        ready=False
    x11=not wayland and Gdk.Display.get_default() is not None
    emit(dict(accessibility=ready,screen_recording=x11,input_monitoring=False,tier0_ax_ready=ready,
              note='XDG portal prompts on capture, global input unavailable' if wayland else 'X11 with xdotool' if shutil.which('xdotool') else 'xdotool missing'))
elif op=='displays':
    emit(list(monitors()))
elif op=='windows':
    emit(windows())
elif op=='tree' or request.get('mode')=='background':
    tree()
elif op=='screen':
    screenshot()
elif op=='cursor':
    _,x,y=Gdk.Display.get_default().get_default_seat().get_pointer().get_position()
    emit(dict(x=x,y=y))
elif op=='input':
    drive()
"#;
