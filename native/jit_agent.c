/* Captures live JIT code and address mappings for jf's native debugger. */
#include <jvmti.h>
#include <jvmticmlr.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <unistd.h>
#include <sys/syscall.h>

static FILE *output;
static char *target;
static jrawMonitorID lock;
static jvmtiEnv *environment;
static unsigned long long next_id;
typedef struct CodeEntry { const void *address; jmethodID method; int live; unsigned long long id; struct CodeEntry *next; } CodeEntry;
static CodeEntry *entries;

static void release(jvmtiEnv *jvmti, void *p) {
    if (p) (*jvmti)->Deallocate(jvmti, p);
}
static void string(FILE *f, const char *s) {
    fputc('"', f);
    for (const unsigned char *p = (const unsigned char *)(s ? s : ""); *p; ++p) {
        if (*p == '"' || *p == '\\') { fputc('\\', f); fputc(*p, f); }
        else if (*p < 32 || *p >= 127) fprintf(f, "\\u%04x", *p);
        else fputc(*p, f);
    }
    fputc('"', f);
}
static int metadata(jvmtiEnv *j, jmethodID m, char **klass, char **name, char **sig) {
    jclass c;
    if ((*j)->GetMethodDeclaringClass(j, m, &c) != JVMTI_ERROR_NONE) return 0;
    if ((*j)->GetClassSignature(j, c, klass, NULL) != JVMTI_ERROR_NONE) return 0;
    if ((*j)->GetMethodName(j, m, name, sig, NULL) != JVMTI_ERROR_NONE) {
        release(j, *klass); *klass = NULL; return 0;
    }
    return 1;
}
typedef struct MethodCache {
    jmethodID method;
    char *klass;
    char *name;
    char *sig;
    jvmtiLineNumberEntry *lines;
    jint line_count;
    int is_instrumented;
} MethodCache;

static void clear_cache(jvmtiEnv *j, MethodCache *c) {
    if (!c->method) return;
    release(j, c->lines);
    release(j, c->klass);
    release(j, c->name);
    release(j, c->sig);
    memset(c, 0, sizeof(*c));
}

static void write_hex(FILE *f, const unsigned char *data, int size) {
    static const char hex[] = "0123456789abcdef";
    char buf[4096];
    int pos = 0;
    for (int i = 0; i < size; ++i) {
        if (pos + 2 > (int)sizeof(buf)) {
            fwrite(buf, 1, (size_t)pos, f);
            pos = 0;
        }
        buf[pos++] = hex[data[i] >> 4];
        buf[pos++] = hex[data[i] & 0x0f];
    }
    if (pos > 0) fwrite(buf, 1, (size_t)pos, f);
}

static jint find_line(const jvmtiLineNumberEntry *lines, jint n, jlocation bci) {
    if (!lines || n <= 0) return 0;
    jint lo = 0, hi = n;
    while (lo < hi) {
        jint mid = lo + (hi - lo) / 2;
        if (lines[mid].start_location <= bci) lo = mid + 1;
        else hi = mid;
    }
    return lo > 0 ? lines[lo - 1].line_number : 0;
}

static void mapping(jvmtiEnv *j, MethodCache *cache, const void *address, jmethodID method, jlocation bci) {
    if (cache->method != method) {
        clear_cache(j, cache);
        char *klass = NULL, *name = NULL, *sig = NULL;
        if (!metadata(j, method, &klass, &name, &sig)) {
            fprintf(output, "{\"address\":%llu,\"bci\":-1,\"line\":0,\"class\":\"\",\"method\":\"\",\"signature\":\"\"}", (unsigned long long)(uintptr_t)address);
            return;
        }
        cache->method = method;
        cache->klass = klass;
        cache->name = name;
        cache->sig = sig;
        cache->is_instrumented = (strcmp(klass, target) == 0 && name[0] != '<');
        if ((*j)->GetLineNumberTable(j, method, &cache->line_count, &cache->lines) != JVMTI_ERROR_NONE) {
            cache->lines = NULL;
            cache->line_count = 0;
        }
    }
    jint line = find_line(cache->lines, cache->line_count, bci);
    /* Instrumented target methods have a 4-byte gate prefix. */
    if (cache->is_instrumented) {
        if (bci >= 4) bci -= 4;
        else { bci = -1; line = 0; }
    }
    fprintf(output, "{\"address\":%llu,\"bci\":%lld,\"line\":%d,\"class\":", (unsigned long long)(uintptr_t)address, (long long)bci, line);
    string(output, cache->klass);
    fputs(",\"method\":", output); string(output, cache->name);
    fputs(",\"signature\":", output); string(output, cache->sig);
    fputc('}', output);
}
static void JNICALL compiled(jvmtiEnv *j, jmethodID method, jint size, const void *code,
                             jint count, const jvmtiAddrLocationMap *map, const void *info) {
    char *klass = NULL, *name = NULL, *sig = NULL;
    if (!metadata(j, method, &klass, &name, &sig)) return;
    if (strcmp(klass, target) != 0) { release(j, klass); release(j, name); release(j, sig); return; }
    (*j)->RawMonitorEnter(j, lock);
    for (CodeEntry *entry = entries; entry; entry = entry->next) {
        if (entry->live && entry->address == code && entry->method == method) {
            (*j)->RawMonitorExit(j, lock);
            release(j, klass); release(j, name); release(j, sig); return;
        }
    }
    CodeEntry *entry = calloc(1, sizeof(*entry));
    if (!entry) { (*j)->RawMonitorExit(j, lock); release(j, klass); release(j, name); release(j, sig); return; }
    entry->address = code; entry->method = method; entry->live = 1; entry->id = ++next_id;
    entry->next = entries; entries = entry;
    fprintf(output, "{\"event\":\"load\",\"address\":%llu,\"size\":%d,\"class\":", (unsigned long long)(uintptr_t)code, size);
    string(output, klass);
    fputs(",\"method\":", output); string(output, name);
    fputs(",\"signature\":", output); string(output, sig);
    fprintf(output, ",\"id\":%llu,\"code\":\"", entry->id);
    write_hex(output, (const unsigned char *)code, size);
    fputs("\",\"mappings\":[", output);
    int written = 0;
    MethodCache cache = {0};
    /* HotSpot supplies innermost inlined scopes as the first frame at each PC. */
    const jvmtiCompiledMethodLoadRecordHeader *header = info;
    int inline_info = 0;
    for (; header; header = header->next) {
        if (header->majorinfoversion != JVMTI_CMLR_MAJOR_VERSION || header->kind != JVMTI_CMLR_INLINE_INFO) continue;
        const jvmtiCompiledMethodLoadInlineRecord *record = (const void *)header;
        for (int i = 0; i < record->numpcs; ++i) {
            const PCStackInfo *pc = &record->pcinfo[i];
            if (pc->numstackframes <= 0) continue;
            if (written++) fputc(',', output);
            mapping(j, &cache, pc->pc, pc->methods[0], pc->bcis[0]);
        }
        inline_info = written > 0;
    }
    if (!inline_info) {
        for (int i = 0; i < count; ++i) {
            if (written++) fputc(',', output);
            mapping(j, &cache, map[i].start_address, method, map[i].location);
        }
    }
    clear_cache(j, &cache);
    fputs("]}\n", output); fflush(output);
    (*j)->RawMonitorExit(j, lock);
    release(j, klass); release(j, name); release(j, sig);
}
static void JNICALL unloaded(jvmtiEnv *j, jmethodID method, const void *code) {
    (*j)->RawMonitorEnter(j, lock);
    for (CodeEntry *entry = entries; entry; entry = entry->next) {
        if (entry->live && entry->address == code && entry->method == method) {
            entry->live = 0;
            fprintf(output, "{\"event\":\"unload\",\"address\":%llu,\"id\":%llu}\n", (unsigned long long)(uintptr_t)code, entry->id);
            fflush(output);
        }
    }
    (*j)->RawMonitorExit(j, lock);
}
static void JNICALL gate(JNIEnv *jni, jclass klass) {
    (void)jni; (void)klass;
    /* Unlike queued notifications, GenerateEvents completes before main proceeds. */
    (*environment)->GenerateEvents(environment, JVMTI_EVENT_COMPILED_METHOD_LOAD);
    (*environment)->RawMonitorEnter(environment, lock);
    static unsigned long long gate_sequence;
    fprintf(output, "{\"event\":\"gate\",\"address\":0,\"tid\":%ld,\"sequence\":%llu}\n", syscall(SYS_gettid), ++gate_sequence);
    fflush(output);
    (*environment)->RawMonitorExit(environment, lock);
    raise(SIGTRAP);
}
static void JNICALL prepared(jvmtiEnv *j, JNIEnv *jni, jthread thread, jclass klass) {
    (void)thread;
    char *signature = NULL;
    if ((*j)->GetClassSignature(j, klass, &signature, NULL) != JVMTI_ERROR_NONE) return;
    if (strcmp(signature, "LJfNativeGate;") == 0) {
        JNINativeMethod method = {"enter", "()V", (void *)gate};
        (*jni)->RegisterNatives(jni, klass, &method, 1);
        (*j)->SetEventNotificationMode(j, JVMTI_DISABLE, JVMTI_EVENT_CLASS_PREPARE, NULL);
    }
    release(j, signature);
}
JNIEXPORT jint JNICALL Agent_OnLoad(JavaVM *vm, char *options, void *reserved) {
    (void)reserved;
    jvmtiEnv *j = NULL;
    if (!options || (*vm)->GetEnv(vm, (void **)&j, JVMTI_VERSION_1_2) != JNI_OK) return JNI_ERR;
    /* Options are an absolute map filename followed by a newline and class signature. */
    char *separator = strchr(options, '\n');
    if (!separator) return JNI_ERR;
    *separator = 0;
    target = strdup(separator + 1);
    output = fopen(options, "w");
    if (!output || !target) return JNI_ERR;
    environment = j;
    jvmtiCapabilities capabilities = {0};
    capabilities.can_generate_compiled_method_load_events = 1;
    capabilities.can_get_line_numbers = 1;
    if ((*j)->AddCapabilities(j, &capabilities) != JVMTI_ERROR_NONE ||
        (*j)->CreateRawMonitor(j, "jf jit output", &lock) != JVMTI_ERROR_NONE) return JNI_ERR;
    jvmtiEventCallbacks callbacks = {0};
    callbacks.ClassPrepare = prepared;
    callbacks.CompiledMethodLoad = compiled;
    callbacks.CompiledMethodUnload = unloaded;
    if ((*j)->SetEventCallbacks(j, &callbacks, sizeof(callbacks)) != JVMTI_ERROR_NONE ||
        (*j)->SetEventNotificationMode(j, JVMTI_ENABLE, JVMTI_EVENT_CLASS_PREPARE, NULL) != JVMTI_ERROR_NONE ||
        (*j)->SetEventNotificationMode(j, JVMTI_ENABLE, JVMTI_EVENT_COMPILED_METHOD_LOAD, NULL) != JVMTI_ERROR_NONE ||
        (*j)->SetEventNotificationMode(j, JVMTI_ENABLE, JVMTI_EVENT_COMPILED_METHOD_UNLOAD, NULL) != JVMTI_ERROR_NONE) return JNI_ERR;
    return JNI_OK;
}
JNIEXPORT void JNICALL Agent_OnUnload(JavaVM *vm) {
    (void)vm;
    if (output) fclose(output);
    free(target);
    while (entries) { CodeEntry *next = entries->next; free(entries); entries = next; }
}
