import java.nio.file.*;
import java.util.*;
import com.google.gson.*;
import jadx.api.*;
import jadx.api.data.*;
import jadx.api.data.impl.*;
import jadx.api.impl.AnnotatedCodeWriter;
import jadx.core.deobf.NameMapper;
import jadx.core.dex.attributes.AFlag;

/** A process-isolated adapter to JADX's own GUI rename data model. */
class F1Jadx {
    static final Gson JSON = new GsonBuilder().setPrettyPrinting().create();
    static JsonObject request;

    static String text(JsonObject o, String key) { return o.get(key).getAsString(); }
    static String normalized(String code) {
        return code.lines().map(s -> s.replace("\t", "    ").replaceAll("[\\p{Cc}]", ""))
            .collect(java.util.stream.Collectors.joining("\n"));
    }
    static String file(JavaClass cls) {
        return "sources/" + cls.getClassNode().getClassInfo().getAliasFullPath() + ".java";
    }
    static ICodeRename decode(JsonElement value) {
        JsonObject r = value.getAsJsonObject();
        String shortId=text(r,"short_id");
        JadxNodeRef ref = new JadxNodeRef(IJavaNodeRef.RefType.valueOf(text(r,"kind")),
            text(r,"class_name"), shortId.isEmpty()?null:shortId);
        JadxCodeRef code = r.has("attach_type") && !r.get("attach_type").isJsonNull()
            ? new JadxCodeRef(CodeRefType.valueOf(text(r,"attach_type")),r.get("index").getAsInt()) : null;
        return new JadxCodeRename(ref, code, text(r,"new_name"));
    }
    static JsonObject encode(ICodeRename rename) {
        JsonObject r = new JsonObject();
        IJavaNodeRef ref = rename.getNodeRef();
        r.addProperty("kind", ref.getType().name());
        r.addProperty("class_name",ref.getDeclaringClass());
        r.addProperty("short_id",ref.getShortId() == null ? "" : ref.getShortId());
        if (rename.getCodeRef()!=null) {
            r.addProperty("attach_type",rename.getCodeRef().getAttachType().name());
            r.addProperty("index",rename.getCodeRef().getIndex());
        }
        r.addProperty("new_name",rename.getNewName());
        return r;
    }
    static JavaNode renameNode(JavaNode node) {
        if (node instanceof JavaMethod && ((JavaMethod)node).isConstructor())
            return node.getDeclaringClass();
        return node;
    }
    static JavaNode at(JadxDecompiler jadx, ICodeInfo info, int pos) {
        jadx.api.metadata.ICodeAnnotation ann=info.getCodeMetadata().getAt(pos);
        if(ann==null) return null;
        switch(ann.getAnnType()) {
            case CLASS: case METHOD: case FIELD: case VAR: case VAR_REF: case DECLARATION:
                return jadx.getJavaNodeByCodeAnnotation(info,ann);
            default: return null;
        }
    }
    static ICodeRename rename(JavaNode node, String name) {
        if (node instanceof JavaVariable) {
            JavaVariable v = (JavaVariable)node;
            return new JadxCodeRename(JadxNodeRef.forMth(v.getMth()), JadxCodeRef.forVar(v), name);
        }
        return new JadxCodeRename(JadxNodeRef.forJavaNode(node), name);
    }
    static boolean allowed(JavaNode node) {
        if (node instanceof JavaVariable) return node.getName()!=null;
        if (node instanceof JavaClass) return !((JavaClass)node).getClassNode().contains(AFlag.DONT_RENAME);
        if (node instanceof JavaField) return !((JavaField)node).getFieldNode().contains(AFlag.DONT_RENAME);
        if (node instanceof JavaMethod) {
            JavaMethod m = (JavaMethod)node;
            return !m.isClassInit() && !m.getMethodNode().contains(AFlag.DONT_RENAME);
        }
        return false;
    }
    static JsonObject symbol(JavaNode raw, String code, int pos) {
        JavaNode node = renameNode(raw);
        JsonObject r = new JsonObject();
        String prefix = code.substring(0,pos);
        int newline = prefix.lastIndexOf('\n');
        r.addProperty("line", 1+(int)prefix.chars().filter(c->c=='\n').count());
        r.addProperty("column", 1+prefix.codePointCount(newline+1,prefix.length()));
        r.addProperty("name",raw.getName());
        r.addProperty("kind",node instanceof JavaVariable?"variable":node instanceof JavaMethod?"method":node instanceof JavaField?"field":"class");
        r.addProperty("full_name",node.getFullName());
        r.addProperty("renamable",allowed(node));
        r.add("target",encode(rename(node,"")));
        return r;
    }
    static JadxDecompiler open(List<ICodeRename> renames, Path output) {
        JadxArgs args = new jadx.cli.JadxCLIArgs().toJadxArgs();
        args.setInputFile(Path.of(text(request,"apk")).toFile());
        args.setOutDir(output.toFile());
        args.setSkipResources(true);
        args.setCodeWriterProvider(AnnotatedCodeWriter::new);
        JadxCodeData data = new JadxCodeData();
        data.setRenames(new ArrayList<>(renames));
        args.setCodeData(data);
        JadxDecompiler jadx = new JadxDecompiler(args);
        jadx.load();
        return jadx;
    }
    static boolean same(ICodeRename a, ICodeRename b) {
        return a.getNodeRef().equals(b.getNodeRef()) && Objects.equals(a.getCodeRef(),b.getCodeRef());
    }
    static void checkCollision(JadxDecompiler jadx, JavaNode node, String name, ICodeInfo info) {
        if(name.isEmpty() || name.equals(node.getName())) return;
        if(node instanceof JavaClass) {
            JavaClass cls=(JavaClass)node;
            for(JavaClass c:jadx.getClassesWithInners()) if(!c.equals(cls) && c.getName().equals(name)
                && c.getPackage().equals(cls.getPackage()) && Objects.equals(c.getDeclaringClass(),cls.getDeclaringClass()))
                throw new IllegalArgumentException("A class already uses that name in this scope");
        } else if(node instanceof JavaField) {
            for(JavaField f:node.getDeclaringClass().getFields()) if(!f.equals(node) && f.getName().equals(name))
                throw new IllegalArgumentException("A field already uses that name in this class");
        } else if(node instanceof JavaMethod) {
            JavaMethod method=(JavaMethod)node;
            for(JavaMethod m:node.getDeclaringClass().getMethods()) if(!m.equals(node) && m.getName().equals(name) && m.getArguments().equals(method.getArguments()))
                throw new IllegalArgumentException("A method already uses that name and argument signature");
        } else if(node instanceof JavaVariable) {
            JavaVariable variable=(JavaVariable)node;
            for(int pos:info.getCodeMetadata().getAsMap().keySet()) {
                JavaNode other=at(jadx,info,pos);
                if(other instanceof JavaVariable && !other.equals(variable) && other.getName().equals(name)
                    && ((JavaVariable)other).getMth().equals(variable.getMth()))
                    throw new IllegalArgumentException("Another variable already uses that name in this method");
            }
        }
    }
    static JavaClass sourceOwner(JavaClass cls) {
        Set<JavaClass> seen = new HashSet<>();
        while (cls.getCodeParent() != null && seen.add(cls)) cls = cls.getCodeParent();
        return cls.getTopParentClass();
    }
    static void addOwner(JavaNode node, Set<String> affected) {
        JavaClass cls = node instanceof JavaClass ? (JavaClass)node : node.getDeclaringClass();
        if (cls != null) affected.add(sourceOwner(cls).getRawName());
    }
    // Match JADX GUI update nodes: owner, symbol users, and override-related methods/users.
    static void collectAffected(JavaNode node, Set<String> affected) {
        addOwner(node, affected);
        if (node instanceof JavaVariable) return;
        for (JavaNode use : node.getUseIn()) addOwner(use, affected);
        if (node instanceof JavaMethod) {
            for (JavaMethod related : ((JavaMethod)node).getOverrideRelatedMethods()) {
                addOwner(related, affected);
                for (JavaNode use : related.getUseIn()) addOwner(use, affected);
            }
        }
    }
    static void saveSource(JadxDecompiler jadx, String raw, Path output) throws Exception {
        JavaClass cls = jadx.searchJavaClassByOrigFullName(raw);
        if (cls == null) throw new IllegalArgumentException("Cannot resolve affected class: " + raw);
        ICodeInfo info = cls.getCodeInfo();
        JavaClass owner = sourceOwner(cls);
        if (!owner.equals(cls)) throw new IllegalArgumentException("Source owner changed while resolving " + raw);
        String relative = file(cls);
        Path path = output.resolve(relative).normalize();
        if (!path.startsWith(output) || info.getCodeStr().isEmpty())
            throw new IllegalArgumentException("Invalid generated source path for " + raw);
        Files.createDirectories(path.getParent());
        // SaveCode uses println(code); preserve the standard JADX trailing newline.
        Files.writeString(path, info.getCodeStr() + System.lineSeparator());
    }
    static int cursorOffset(String code,int line,int column) {
        if(line<1 || column<1) throw new IllegalArgumentException("Line and column are 1-based");
        int offset=0;
        for(int i=1;i<line;i++) {offset=code.indexOf('\n',offset)+1;if(offset==0) throw new IllegalArgumentException("Line outside source");}
        int end=code.indexOf('\n',offset);if(end<0) end=code.length();
        String current=code.substring(offset,end);
        if(column>current.codePointCount(0,current.length())) throw new IllegalArgumentException("Column outside source");
        offset+=current.offsetByCodePoints(0,column-1);
        if(!Character.isJavaIdentifierPart(code.codePointAt(offset))) throw new IllegalArgumentException("Place the cursor on a symbol identifier");
        while(offset>0 && Character.isJavaIdentifierPart(code.codePointBefore(offset))) offset=code.offsetByCodePoints(offset,-1);
        return offset;
    }
    static JsonObject position(String code,int offset) {
        if(offset<0 || offset>code.length()) throw new IllegalArgumentException("JADX definition has no source position");
        String prefix=code.substring(0,offset);int newline=prefix.lastIndexOf('\n');
        JsonObject p=new JsonObject();p.addProperty("line",1+(int)prefix.chars().filter(c->c=='\n').count());
        p.addProperty("column",1+prefix.codePointCount(newline+1,prefix.length()));return p;
    }
    static JsonObject definition(JadxDecompiler jadx,JavaNode node,String sourceCode,int start) {
        JavaClass declared=node instanceof JavaClass?(JavaClass)node:node.getDeclaringClass();
        if(declared==null || jadx.searchJavaClassByOrigFullName(declared.getRawName())==null)
            throw new IllegalArgumentException("No decompiled definition in this APK (external or Android SDK symbol)");
        declared.getTopParentClass().getCodeInfo();
        JavaClass owner=sourceOwner(declared);ICodeInfo target=owner.getCodeInfo();
        int pos=node.getDefPos();
        // Implicit/default constructors have no printed declaration; link their class.
        if(pos<=0 && node instanceof JavaMethod && ((JavaMethod)node).isConstructor()) {node=declared;pos=node.getDefPos();}
        if(pos<=0) throw new IllegalArgumentException("JADX has no navigable declaration for this symbol");
        int end=start;
        while(end<sourceCode.length() && Character.isJavaIdentifierPart(sourceCode.codePointAt(end))) end=sourceCode.offsetByCodePoints(end,1);
        JsonObject result=position(target.getCodeStr(),pos);
        result.addProperty("file",file(owner));result.addProperty("code",normalized(target.getCodeStr()));
        result.addProperty("name",node.getName());result.addProperty("full_name",node.getFullName());
        result.addProperty("kind",node instanceof JavaVariable?"variable":node instanceof JavaMethod?"method":node instanceof JavaField?"field":"class");
        result.add("origin",position(sourceCode,start));result.add("origin_end",position(sourceCode,end));
        result.add("target",encode(rename(node,"")));return result;
    }
    static JsonObject run(Path output) throws Exception {
        List<ICodeRename> renames = new ArrayList<>();
        for (JsonElement r : request.getAsJsonArray("renames")) renames.add(decode(r));
        String op = text(request,"operation");
        JsonObject response = new JsonObject();
        Map<String,String> before = new TreeMap<>();
        JavaNode target = null;
        Set<String> affected = new TreeSet<>();
        try (JadxDecompiler jadx = open(renames,output)) {
            response.addProperty("jadx_version",JadxDecompiler.getVersion());
            if (op.equals("graph")) {
                Map<String,Set<String>> edges=new TreeMap<>();
                Map<String,String> files=new TreeMap<>();
                for(JavaClass cls:jadx.getClasses()) {
                    String name=cls.getRawName(); edges.putIfAbsent(name,new TreeSet<>()); files.put(name,file(cls));
                }
                // UsageInfo is built from bytecode during load; no whole-APK decompilation.
                for(JavaClass cls:jadx.getClassesWithInners()) {
                    String dependency=cls.getClassNode().getTopParentClass().getClassInfo().getRawName();
                    for(jadx.core.dex.nodes.ClassNode user:cls.getClassNode().getUseIn()) {
                        String owner=user.getTopParentClass().getClassInfo().getRawName();
                        if(!owner.equals(dependency) && edges.containsKey(owner) && files.containsKey(dependency)) edges.get(owner).add(dependency);
                    }
                }
                JsonArray classes=new JsonArray();
                for(String name:files.keySet()) {
                    JsonObject cls=new JsonObject();cls.addProperty("name",name);cls.addProperty("file",files.get(name));cls.add("dependencies",JSON.toJsonTree(edges.get(name)));classes.add(cls);
                }
                response.add("classes",classes);return response;
            }
            if (!op.equals("generate")) {
                JavaClass cls = null;
                for (JavaClass c: jadx.getClasses()) if (file(c).equals(text(request,"file"))) { cls=c; break; }
                if (cls==null) throw new IllegalArgumentException("JADX cannot resolve this source file to an APK class");
                ICodeInfo info = cls.getCodeInfo();
                String code = info.getCodeStr();
                if (!normalized(code).equals(text(request,"expected_code")))
                    throw new IllegalArgumentException("Source differs from JADX output. Re-decompile with the same JADX version before using symbol operations; edited source is never rewritten silently.");
                if (op.equals("symbols")) {
                    JsonArray symbols = new JsonArray();
                    for (int pos: new TreeSet<>(info.getCodeMetadata().getAsMap().keySet())) {
                        JavaNode node = at(jadx,info,pos);
                        if (node!=null && (node instanceof JavaClass || node instanceof JavaMethod || node instanceof JavaField || node instanceof JavaVariable)) {
                            if (symbols.size()>=20000) throw new IllegalArgumentException("Too many symbols in source file");
                            symbols.add(symbol(node,code,pos));
                        }
                    }
                    response.add("symbols",symbols);
                    JsonArray methods=new JsonArray();
                    List<JavaClass> owners=new ArrayList<>();owners.add(cls);owners.addAll(cls.getInnerClasses());
                    for(JavaClass owner:owners) for(JavaMethod method:owner.getMethods()) {
                        String body=method.getCodeStr();
                        if(body!=null && !body.isEmpty()) {
                            JsonObject context=new JsonObject();context.add("target",encode(rename(method,"")));context.addProperty("code",body);methods.add(context);
                        }
                    }
                    response.add("methods",methods);
                    return response;
                }
                int start=cursorOffset(code,request.get("line").getAsInt(),request.get("column").getAsInt());
                target=at(jadx,info,start);
                if(target==null) throw new IllegalArgumentException("No JADX symbol at this location (strings/comments are not navigable identifiers)");
                if(op.equals("definition")) {
                    response.add("definition",definition(jadx,target,code,start));return response;
                }
                target=renameNode(target);
                if(!allowed(target)) throw new IllegalArgumentException("This symbol cannot be renamed by JADX");
                String owner=target.getTopParentClass().getRawName();
                if(jadx.getClasses().stream().noneMatch(c->c.getRawName().equals(owner)))
                    throw new IllegalArgumentException("Only symbols belonging to this APK can be renamed");
                String name=text(request,"new_name");
                if(!name.isEmpty() && (!NameMapper.isValidIdentifier(name) || NameMapper.isReserved(name))) throw new IllegalArgumentException("New name must be a valid Java identifier");
                checkCollision(jadx,target,name,info);
                response.add("symbol",symbol(target,code,start));
                collectAffected(target, affected);
                ICodeRename replacement=rename(target,name);
                // Match JADX GUI: discard conflicting override aliases before recording this rename.
                if(target instanceof JavaMethod) for(JavaMethod related:((JavaMethod)target).getOverrideRelatedMethods()) {
                    ICodeRename ref=rename(related,""); renames.removeIf(r->same(r,ref));
                }
                renames.removeIf(r->same(r,replacement));
                if(!name.isEmpty()) renames.add(replacement);
            }
            for(JavaClass c:jadx.getClassesWithInners()) before.put(c.getRawName(),file(c.getTopParentClass()));
            if (!op.equals("generate")) {
                for(String raw: affected) saveSource(jadx, raw, output.resolve("before"));
            }
        }
        // Reload from bytecode with code-data, exactly as on reopening a JADX GUI project.
        try(JadxDecompiler jadx=open(renames,output.resolve("after"))) {
            if(op.equals("generate")) jadx.saveSources();
            else for(String raw: affected) saveSource(jadx, raw, output.resolve("after"));
            JsonObject paths=new JsonObject();
            JsonObject classes=new JsonObject();
            JsonObject changes=new JsonObject();
            for(JavaClass c:jadx.getClassesWithInners()) {
                String path=file(c.getTopParentClass());
                classes.addProperty(c.getRawName(),path);
                String old=before.get(c.getRawName());
                if(old!=null && !old.equals(path)) paths.addProperty(old,path);
                if(affected.contains(c.getRawName()) && old!=null) changes.addProperty(old,path);
            }
            response.add("paths",paths);
            response.add("changes",changes);
            response.add("classes",classes);
            response.addProperty("errors",jadx.getErrorsCount());
        }
        JsonArray saved=new JsonArray(); for(ICodeRename r:renames) saved.add(encode(r));
        response.add("renames",saved);
        return response;
    }
    public static void main(String[] args) throws Exception {
        Path result=Path.of(args[1]);
        try {
            request=JsonParser.parseString(Files.readString(Path.of(args[0]))).getAsJsonObject();
            JsonObject response=run(Path.of(args[2]));
            Files.writeString(result,JSON.toJson(response));
        } catch(Throwable e) {
            JsonObject error=new JsonObject(); error.addProperty("error",e.toString());
            Files.writeString(result,JSON.toJson(error));
            e.printStackTrace(); System.exit(1);
        }
    }
}
