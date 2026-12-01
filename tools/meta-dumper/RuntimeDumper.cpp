
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cstdint>
#include <cstdio>
#include <cstring>

static FILE* g_log = nullptr;
static const char* g_outDir = nullptr;
static void Log(const char* fmt, ...) {
    if (!g_log) return;
    va_list ap; va_start(ap, fmt); vfprintf(g_log, fmt, ap); va_end(ap); fflush(g_log);
}

struct Il2CppDomain; struct Il2CppAssembly; struct Il2CppImage;
struct Il2CppClass; struct Il2CppType; struct MethodInfo; struct FieldInfo;

#define DECL(ret, name, args) typedef ret (*fn_##name) args; static fn_##name s_##name;
DECL(Il2CppDomain*, domain_get, ())
DECL(Il2CppAssembly**, domain_get_assemblies, (Il2CppDomain*, size_t*))
DECL(const Il2CppImage*, assembly_get_image, (const Il2CppAssembly*))
DECL(const char*, image_get_name, (const Il2CppImage*))
DECL(size_t, image_get_class_count, (const Il2CppImage*))
DECL(Il2CppClass*, image_get_class, (const Il2CppImage*, size_t))
DECL(const char*, class_get_name, (Il2CppClass*))
DECL(const char*, class_get_namespace, (Il2CppClass*))
DECL(Il2CppClass*, class_get_parent, (Il2CppClass*))
DECL(const Il2CppType*, class_get_type, (Il2CppClass*))
DECL(int, class_value_size, (Il2CppClass*, uint32_t*))
DECL(FieldInfo*, class_get_fields, (Il2CppClass*, void**))
DECL(const MethodInfo*, class_get_methods, (Il2CppClass*, void**))
DECL(int32_t, field_get_offset, (FieldInfo*))
DECL(const char*, field_get_name, (FieldInfo*))
DECL(const Il2CppType*, field_get_type, (FieldInfo*))
DECL(uint32_t, field_get_flags, (FieldInfo*))
DECL(const char*, method_get_name, (const MethodInfo*))
DECL(const Il2CppType*, method_get_return_type, (const MethodInfo*))
DECL(uint32_t, method_get_param_count, (const MethodInfo*))
DECL(const Il2CppType*, method_get_param, (const MethodInfo*, uint32_t))
DECL(bool, method_is_instance, (const MethodInfo*))
DECL(int, type_get_type, (const Il2CppType*))
DECL(Il2CppClass*, type_get_class_or_element_class, (const Il2CppType*))
#undef DECL

static bool ResolveAPI(HMODULE h) {
#define R(n) s_##n=(fn_##n)GetProcAddress(h,"il2cpp_"#n)
    R(domain_get);R(domain_get_assemblies);R(assembly_get_image);
    R(image_get_name);R(image_get_class_count);R(image_get_class);
    R(class_get_name);R(class_get_namespace);R(class_get_parent);
    R(class_get_type);R(class_value_size);R(class_get_fields);
    R(class_get_methods);R(field_get_offset);R(field_get_name);
    R(field_get_type);R(field_get_flags);R(method_get_name);
    R(method_get_return_type);R(method_get_param_count);R(method_get_param);
    R(method_is_instance);R(type_get_type);R(type_get_class_or_element_class);
#undef R
    return s_domain_get&&s_class_get_name&&s_image_get_class;
}

static void fput_jstr(FILE* f, const char* s) {
    fputc('"',f);
    if(s) for(;*s;s++){
        switch(*s){case '"':fputs("\\\"",f);break;case '\\':fputs("\\\\",f);break;
        case '\n':fputs("\\n",f);break;default:
        if((unsigned char)*s<0x20)fprintf(f,"\\u%04x",(unsigned char)*s);else fputc(*s,f);}
    }
    fputc('"',f);
}
static void fput_tn(FILE* f, const Il2CppType* t) {
    if(!t){fputs("\"void*\"",f);return;}
    int e=s_type_get_type(t); fputc('"',f);
    switch(e){
    case 0x01:fputs("void",f);break;case 0x02:fputs("bool",f);break;
    case 0x04:fputs("int8_t",f);break;case 0x05:fputs("uint8_t",f);break;
    case 0x06:fputs("int16_t",f);break;case 0x07:fputs("uint16_t",f);break;
    case 0x08:fputs("int32_t",f);break;case 0x09:fputs("uint32_t",f);break;
    case 0x0a:fputs("int64_t",f);break;case 0x0b:fputs("uint64_t",f);break;
    case 0x0c:fputs("float",f);break;case 0x0d:fputs("double",f);break;
    case 0x0e:fputs("String*",f);break;case 0x1c:fputs("Object*",f);break;
    case 0x11:case 0x12:case 0x1d:case 0x15:{
        Il2CppClass*k=s_type_get_class_or_element_class?s_type_get_class_or_element_class(t):0;
        const char*n=k?s_class_get_name(k):0;
        fputs(n?n:"void*",f);
        if(e==0x1d)fputs("__Array*",f);else if(e!=0x11)fputc('*',f);break;}
    default:fputs("void*",f);}
    fputc('"',f);
}

static Il2CppClass* sg(const Il2CppImage*i,size_t n){__try{return s_image_get_class(i,n);}__except(1){return 0;}}
static const char* sn(Il2CppClass*k){__try{return s_class_get_name(k);}__except(1){return 0;}}
static const char* sns(Il2CppClass*k){__try{return s_class_get_namespace(k);}__except(1){return "";}}
static Il2CppClass* sp(Il2CppClass*k){__try{return s_class_get_parent(k);}__except(1){return 0;}}

static int dump_fields(FILE*fp,Il2CppClass*k){
    __try{void*it=0;int c=0;bool f=true;
    while(FieldInfo*fi=s_class_get_fields(k,&it)){
        const char*n=s_field_get_name(fi);if(!n)continue;
        int32_t o=s_field_get_offset(fi);uint32_t fl=s_field_get_flags?s_field_get_flags(fi):0;
        const Il2CppType*t=s_field_get_type(fi);int te=t?s_type_get_type(t):0;
        if(!f)fputc(',',fp);f=false;c++;
        fputs("\n      {\"name\":",fp);fput_jstr(fp,n);
        fprintf(fp,",\"offset\":%d,\"typeEnum\":%d,\"typeName\":",o,te);fput_tn(fp,t);
        if(fl&0x10)fputs(",\"static\":true",fp);if(fl&0x40)fputs(",\"const\":true",fp);
        fputc('}',fp);}return c;}__except(1){return 0;}
}

static int dump_methods(FILE*fp,Il2CppClass*k,uintptr_t base){
    __try{void*it=0;int c=0;bool f=true;
    while(const MethodInfo*m=s_class_get_methods(k,&it)){
        const char*n=s_method_get_name(m);if(!n)continue;
        bool inst=s_method_is_instance?s_method_is_instance(m):true;
        uint32_t pc=s_method_get_param_count(m);
        uintptr_t mp=*(uintptr_t*)m;uint32_t rva=(mp&&base)?(uint32_t)(mp-base):0;
        if(!f)fputc(',',fp);f=false;c++;
        fputs("\n      {\"name\":",fp);fput_jstr(fp,n);
        fprintf(fp,",\"rva\":%u,\"instance\":%s,\"return\":",rva,inst?"true":"false");
        fput_tn(fp,s_method_get_return_type(m));fputs(",\"params\":[",fp);
        for(uint32_t i=0;i<pc;i++){if(i)fputc(',',fp);fput_tn(fp,s_method_get_param(m,i));}
        fputs("]}",fp);}return c;}__except(1){return 0;}
}

static void DumpAll(){
    char p[MAX_PATH];snprintf(p,MAX_PATH,"%s\\il2cpp-dump.json",g_outDir);
    Log("Output: %s\n",p);
    FILE*fp=fopen(p,"w");if(!fp){Log("fopen fail\n");return;}
    Log("file opened ok\n");
    fputs("{\n\"version\":1,\n\"assemblies\":[\n",fp);fflush(fp);
    Log("calling domain_get...\n");
    Il2CppDomain*dom=0;
    __try{dom=s_domain_get();}__except(1){Log("domain_get CRASHED\n");fclose(fp);return;}
    Log("domain=%p\n",dom);
    if(!dom){Log("domain null\n");fclose(fp);return;}
    size_t ac=0;
    Log("calling domain_get_assemblies...\n");
    Il2CppAssembly**aa=0;
    __try{aa=s_domain_get_assemblies(dom,&ac);}__except(1){Log("get_assemblies CRASHED\n");fclose(fp);return;}
    Log("%zu assemblies at %p\n",ac,aa);
    int tC=0,tM=0,tF=0,sk=0;bool fa=true;
    uintptr_t base=(uintptr_t)GetModuleHandleW(L"GameAssembly.dll");
    for(size_t ai=0;ai<ac;ai++){
        const Il2CppImage*img=0;
        __try{img=s_assembly_get_image(aa[ai]);}__except(1){continue;}
        if(!img)continue;
        const char*in=0;__try{in=s_image_get_name(img);}__except(1){in="?";}
        size_t cc=0;__try{cc=s_image_get_class_count(img);}__except(1){continue;}
        Log("[%zu] %s: %zu\n",ai+1,in?in:"?",cc);
        if(!fa)fputs(",\n",fp);fa=false;
        fputs("  {\"image\":",fp);fput_jstr(fp,in);fputs(",\"classes\":[\n",fp);
        bool fc=true;
        for(size_t ci=0;ci<cc;ci++){
            Il2CppClass*k=sg(img,ci);if(!k)continue;
            const char*nm=sn(k);if(!nm){sk++;continue;}
            const char*ns=sns(k);
            Il2CppClass*par=sp(k);const char*pn=par?sn(par):0;const char*pns=par?sns(par):0;
            const Il2CppType*ct=0;__try{ct=s_class_get_type(k);}__except(1){}
            int te=ct?s_type_get_type(ct):0;
            int vs=0;if(te==0x11){__try{uint32_t a=0;vs=s_class_value_size(k,&a);}__except(1){}}
            if(!fc)fputs(",\n",fp);fc=false;tC++;
            fputs("    {\"name\":",fp);fput_jstr(fp,nm);
            fputs(",\"namespace\":",fp);fput_jstr(fp,ns);
            if(pn){fputs(",\"parent\":",fp);fput_jstr(fp,pn);fputs(",\"parentNs\":",fp);fput_jstr(fp,pns?pns:"");}
            fprintf(fp,",\"typeEnum\":%d",te);
            if(vs>0)fprintf(fp,",\"valueSize\":%d",vs);
            fputs(",\"fields\":[",fp);tF+=dump_fields(fp,k);fputs("]",fp);
            fputs(",\"methods\":[",fp);tM+=dump_methods(fp,k,base);fputs("]",fp);
            fputc('}',fp);
        }
        fputs("\n  ]}",fp);fflush(fp);
    }
    fprintf(fp,"\n],\n\"stats\":{\"assemblies\":%zu,\"classes\":%d,\"methods\":%d,\"fields\":%d,\"skipped\":%d}\n}\n",ac,tC,tM,tF,sk);
    fclose(fp);Log("Done: %d/%d/%d/%d\n",tC,tM,tF,sk);
    char sg2[MAX_PATH];snprintf(sg2,MAX_PATH,"%s\\dump-done.dat",g_outDir);
    FILE*sf=fopen(sg2,"w");if(sf){fprintf(sf,"OK classes=%d methods=%d fields=%d\n",tC,tM,tF);fclose(sf);}
}

static DWORD WINAPI Worker(LPVOID){
    char lp[MAX_PATH];snprintf(lp,MAX_PATH,"%s\\dumper-log.txt",g_outDir);
    g_log=fopen(lp,"w");Log("Started\n");
    HMODULE h=0;
    for(int i=0;i<60&&!h;i++){h=GetModuleHandleW(L"GameAssembly.dll");if(!h)Sleep(2000);}
    if(!h){Log("GA not found\n");fclose(g_log);return 1;}
    Log("GA=%p, waiting 8s\n",h);Sleep(8000);
    if(!ResolveAPI(h)){Log("API fail\n");fclose(g_log);return 1;}
    Il2CppDomain*d=s_domain_get();
    if(!d){Log("retry 15s\n");Sleep(15000);d=s_domain_get();}
    if(!d){Log("domain null\n");fclose(g_log);return 1;}
    __try{DumpAll();}__except(1){Log("EXCEPTION\n");}
    if(g_log)fclose(g_log);return 0;
}

BOOL APIENTRY DllMain(HMODULE hm,DWORD r,LPVOID){
    if(r==DLL_PROCESS_ATTACH){
        DisableThreadLibraryCalls(hm);
        static char d[MAX_PATH];GetModuleFileNameA(hm,d,MAX_PATH);
        char*s=strrchr(d,'\\');if(s)*s=0;g_outDir=d;
        CreateThread(0,0,Worker,0,0,0);
    }return TRUE;
}
