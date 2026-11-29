import java.lang.classfile.*;
import java.lang.constant.*;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

/** Adds entry rendezvous points for compiled target methods for the native debugger (JDK 24+). */
public final class JfJitAgent {
    public static void premain(String target, Instrumentation instrumentation) throws Exception {
        Class.forName("JfNativeGate");
        instrumentation.addTransformer(new ClassFileTransformer() {
            public byte[] transform(ClassLoader loader, String name, Class<?> type,
                                    ProtectionDomain domain, byte[] bytes) {
                if (name == null || !name.equals(target.replace('.', '/'))) return null;
                ClassFile classFile = ClassFile.of();
                return classFile.transformClass(classFile.parse(bytes),
                    ClassTransform.transformingMethodBodies(
                        method -> !method.methodName().equalsString("<init>") &&
                                  !method.methodName().equalsString("<clinit>"),
                        new CodeTransform() {
                            public void atStart(CodeBuilder builder) {
                                builder.invokestatic(ClassDesc.of("JfNativeGate"), "enter",
                                                     MethodTypeDesc.of(ConstantDescs.CD_void));
                                builder.nop(); // Keep tableswitch/lookupswitch alignment unchanged.
                            }
                            public void accept(CodeBuilder builder, CodeElement element) {
                                builder.with(element);
                            }
                        }));
            }
        });
    }
}
