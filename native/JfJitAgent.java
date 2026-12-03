import java.lang.classfile.*;
import java.lang.constant.*;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

/** Adds entry rendezvous points for compiled target methods for the native debugger (JDK 24+). */
public final class JfJitAgent {
    private static final ClassDesc GATE_CLASS = ClassDesc.of("JfNativeGate");
    private static final MethodTypeDesc VOID_TYPE = MethodTypeDesc.of(ConstantDescs.CD_void);

    public static void premain(String target, Instrumentation instrumentation) throws Exception {
        Class.forName("JfNativeGate");
        String internalTarget = target.replace('.', '/');
        ClassFileTransformer transformer = new ClassFileTransformer() {
            public byte[] transform(ClassLoader loader, String name, Class<?> type,
                                    ProtectionDomain domain, byte[] bytes) {
                if (name == null || !name.equals(internalTarget)) return null;
                instrumentation.removeTransformer(this);
                ClassFile classFile = ClassFile.of();
                return classFile.transformClass(classFile.parse(bytes),
                    ClassTransform.transformingMethodBodies(
                        method -> !method.methodName().equalsString("<init>") &&
                                  !method.methodName().equalsString("<clinit>"),
                        new CodeTransform() {
                            public void atStart(CodeBuilder builder) {
                                builder.invokestatic(GATE_CLASS, "enter", VOID_TYPE);
                                builder.nop(); // Keep tableswitch/lookupswitch alignment unchanged.
                            }
                            public void accept(CodeBuilder builder, CodeElement element) {
                                builder.with(element);
                            }
                        }));
            }
        };
        instrumentation.addTransformer(transformer);
    }
}
